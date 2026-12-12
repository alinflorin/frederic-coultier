//! The `.fc` project container.
//!
//! A `.fc` file is a zip archive holding everything a project needs:
//!
//! | entry           | content                                              |
//! |-----------------|------------------------------------------------------|
//! | `manifest.json` | `{ format, version, app }`, checked on open          |
//! | `src/NAME`      | one source file of the model, in tab order (v2)      |
//! | `model.scad`    | the OpenSCAD source of a v1 project (read only)      |
//! | `settings.json` | project settings (material, render, printing, ...)   |
//! | `chat.json`     | the design conversation                              |
//! | `supports.json` | print supports                                       |
//! | `history.json`  | version history: snapshots of source, settings, supports |
//! | `assets/NAME`   | meshes the model `import()`s (see `assets.rs`), one entry per file |
//!
//! `settings`, `chat`, `supports` and `history` are opaque JSON here: the frontend owns
//! their schema and fills in defaults for anything missing, so older files
//! keep opening as the schema grows.

use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use zip::write::SimpleFileOptions;
use crate::engine::SourceFile;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

pub const FORMAT: &str = "frederic-coultier-project";
pub const VERSION: u32 = 2;
const EXTENSION: &str = "fc";
/// Upper bound for a single entry, so a hostile file can't exhaust memory. 256 MB matches what the
/// mesh import accepts; a long chat with pictures can also reach tens of megabytes.
const MAX_ENTRY_BYTES: u64 = 256 * 1024 * 1024;

#[derive(Debug, thiserror::Error)]
pub enum ProjectError {
    #[error("{0}")]
    Io(#[from] std::io::Error),
    #[error("not a valid project file: {0}")]
    Archive(#[from] zip::result::ZipError),
    #[error("not a valid project file: {0}")]
    Json(#[from] serde_json::Error),
    #[error("this is not a Frederic Coultier project")]
    WrongFormat,
    #[error(
        "this project was made with a newer version of the app (file version {0}, supported {VERSION})"
    )]
    TooNew(u32),
    #[error("project file is missing {0}")]
    Missing(&'static str),
    #[error("the file name {0:?} is not valid")]
    BadName(String),
    #[error("project entry {0} is too large")]
    TooLarge(&'static str),
}

#[derive(Serialize, Deserialize)]
struct Manifest {
    format: String,
    version: u32,
    app: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Project {
    /// The source files, in tab order. Which engine compiles each is told by its extension (see `engine`).
    pub files: Vec<SourceFile>,
    pub settings: Value,
    pub chat: Value,
    pub supports: Value,
    #[serde(default)]
    pub history: Value,
    /// Imported meshes by file name. Never sent to or from the frontend (they live in `assets`,
    /// and only travel to and from the archive).
    #[serde(skip)]
    pub assets: std::collections::BTreeMap<String, Vec<u8>>,
}

fn read_entry<R: Read + std::io::Seek>(
    zip: &mut ZipArchive<R>,
    name: &'static str,
) -> Result<Option<Vec<u8>>, ProjectError> {
    let entry = match zip.by_name(name) {
        Ok(e) => e,
        Err(zip::result::ZipError::FileNotFound) => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    let mut buf = Vec::new();
    entry.take(MAX_ENTRY_BYTES + 1).read_to_end(&mut buf)?;
    if buf.len() as u64 > MAX_ENTRY_BYTES {
        return Err(ProjectError::TooLarge(name));
    }
    Ok(Some(buf))
}

fn read_json<R: Read + std::io::Seek>(
    zip: &mut ZipArchive<R>,
    name: &'static str,
    default: Value,
) -> Result<Value, ProjectError> {
    match read_entry(zip, name)? {
        Some(bytes) => Ok(serde_json::from_slice(&bytes)?),
        None => Ok(default),
    }
}

pub fn read_project(path: &Path) -> Result<Project, ProjectError> {
    let mut zip = ZipArchive::new(File::open(path)?)?;

    let manifest: Manifest = serde_json::from_slice(
        &read_entry(&mut zip, "manifest.json")?.ok_or(ProjectError::WrongFormat)?,
    )
    .map_err(|_| ProjectError::WrongFormat)?;
    if manifest.format != FORMAT {
        return Err(ProjectError::WrongFormat);
    }
    if manifest.version > VERSION {
        return Err(ProjectError::TooNew(manifest.version));
    }

    let mut files = Vec::new();
    let src_names: Vec<String> = zip
        .file_names()
        .filter_map(|n| n.ok())
        .filter_map(|n| n.strip_prefix("src/").map(str::to_owned))
        .filter(|n| !n.is_empty() && !n.contains(['/', '\\']))
        .collect();
    for name in src_names {
        let entry = zip.by_name(&format!("src/{name}"))?;
        let mut buf = Vec::new();
        entry.take(MAX_ENTRY_BYTES + 1).read_to_end(&mut buf)?;
        if buf.len() as u64 > MAX_ENTRY_BYTES {
            return Err(ProjectError::TooLarge("src"));
        }
        files.push(SourceFile { name, text: String::from_utf8_lossy(&buf).into_owned() });
    }
    if files.is_empty() && manifest.version < 2 {
        // a v1 project: one OpenSCAD source (from version 2 on, a project may have no file at all)
        let source = read_entry(&mut zip, "model.scad")?.ok_or(ProjectError::Missing("src/"))?;
        files.push(SourceFile { name: "model.scad".into(), text: String::from_utf8_lossy(&source).into_owned() });
    }
    let mut assets = std::collections::BTreeMap::new();
    let names: Vec<String> = zip
        .file_names()
        .filter_map(|n| n.ok())
        .filter_map(|n| n.strip_prefix("assets/").map(str::to_owned))
        .filter(|n| !n.is_empty() && !n.contains(['/', '\\']))
        .collect();
    for name in names {
        let entry = zip.by_name(&format!("assets/{name}"))?;
        let mut buf = Vec::new();
        entry.take(MAX_ENTRY_BYTES + 1).read_to_end(&mut buf)?;
        if buf.len() as u64 > MAX_ENTRY_BYTES {
            return Err(ProjectError::TooLarge("assets"));
        }
        assets.insert(name, buf);
    }
    Ok(Project {
        assets,
        files,
        settings: read_json(&mut zip, "settings.json", json!({}))?,
        chat: read_json(&mut zip, "chat.json", json!([]))?,
        supports: read_json(&mut zip, "supports.json", json!({}))?,
        history: read_json(&mut zip, "history.json", json!([]))?,
    })
}

/// Writes the project atomically (temp file + rename) so a crash or full disk
/// can't destroy an existing file. Returns the path actually written, which
/// gets a `.fc` extension if the caller left it off.
pub fn write_project(path: &Path, project: &Project) -> Result<PathBuf, ProjectError> {
    let mut target = path.to_path_buf();
    if target.extension().and_then(|e| e.to_str()) != Some(EXTENSION) {
        let mut name = target.file_name().unwrap_or_default().to_os_string();
        name.push(".");
        name.push(EXTENSION);
        target.set_file_name(name);
    }

    let mut tmp_name = target.file_name().unwrap_or_default().to_os_string();
    tmp_name.push(".tmp");
    let tmp = target.with_file_name(tmp_name);

    let result = (|| -> Result<(), ProjectError> {
        let mut zip = ZipWriter::new(File::create(&tmp)?);
        let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        let manifest = Manifest {
            format: FORMAT.into(),
            version: VERSION,
            app: env!("CARGO_PKG_VERSION").into(),
        };
        let entries: [(&str, Vec<u8>); 5] = [
            ("manifest.json", serde_json::to_vec_pretty(&manifest)?),
            (
                "settings.json",
                serde_json::to_vec_pretty(&project.settings)?,
            ),
            ("chat.json", serde_json::to_vec_pretty(&project.chat)?),
            (
                "supports.json",
                serde_json::to_vec_pretty(&project.supports)?,
            ),
            ("history.json", serde_json::to_vec(&project.history)?),
        ];
        for (name, bytes) in entries {
            zip.start_file(name, opts)?;
            zip.write_all(&bytes)?;
        }
        for f in &project.files {
            if f.name.is_empty() || f.name.contains(['/', '\\']) {
                return Err(ProjectError::BadName(f.name.clone()));
            }
            zip.start_file(format!("src/{}", f.name), opts)?;
            zip.write_all(f.text.as_bytes())?;
        }
        for (name, bytes) in &project.assets {
            zip.start_file(format!("assets/{name}"), opts)?;
            zip.write_all(bytes)?;
        }
        zip.finish()?.sync_all()?;
        fs::rename(&tmp, &target)?;
        Ok(())
    })();

    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result.map(|()| target)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Project {
        Project {
            files: vec![
                SourceFile { name: "ring.scad".into(), text: "cube(1);\n// ünïcode ✓\n".into() },
                SourceFile { name: "stone.manifold.js".into(), text: "return Manifold.cube(1);".into() },
                SourceFile { name: "stone.test.manifold.js".into(), text: "test('size', () => expect(build().volume).toBeCloseTo(1));".into() },
            ],
            settings: json!({ "general": { "name": "Ring" } }),
            chat: json!([{ "id": "1", "role": "user", "text": "hi" }]),
            supports: json!({ "auto": 3 }),
            history: json!([{ "id": "s1", "label": "first" }]),
            assets: [("part.stl".to_string(), vec![0u8, 1, 2, 255])].into(),
        }
    }

    #[test]
    fn round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let written = write_project(&dir.path().join("ring"), &sample()).unwrap();
        assert_eq!(written.file_name().unwrap(), "ring.fc");
        assert_eq!(read_project(&written).unwrap(), sample());
        assert!(!dir.path().join("ring.fc.tmp").exists());
    }

    #[test]
    fn overwrite_keeps_file_valid() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.fc");
        write_project(&path, &sample()).unwrap();
        let mut p = sample();
        p.files[0].text = "sphere(2);".into();
        write_project(&path, &p).unwrap();
        assert_eq!(read_project(&path).unwrap().files[0].text, "sphere(2);");
    }

    #[test]
    fn rejects_foreign_zip_and_garbage() {
        let dir = tempfile::tempdir().unwrap();
        let junk = dir.path().join("junk.fc");
        fs::write(&junk, b"definitely not a zip").unwrap();
        assert!(read_project(&junk).is_err());

        let other = dir.path().join("other.fc");
        let mut zip = ZipWriter::new(File::create(&other).unwrap());
        zip.start_file("hello.txt", SimpleFileOptions::default())
            .unwrap();
        zip.write_all(b"hi").unwrap();
        zip.finish().unwrap();
        assert!(matches!(
            read_project(&other),
            Err(ProjectError::WrongFormat)
        ));
    }

    #[test]
    fn rejects_newer_version() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("new.fc");
        let mut zip = ZipWriter::new(File::create(&path).unwrap());
        zip.start_file("manifest.json", SimpleFileOptions::default())
            .unwrap();
        zip.write_all(br#"{"format":"frederic-coultier-project","version":99,"app":"9.0.0"}"#)
            .unwrap();
        zip.finish().unwrap();
        assert!(matches!(read_project(&path), Err(ProjectError::TooNew(99))));
    }

    #[test]
    fn missing_optional_entries_get_defaults() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("min.fc");
        let mut zip = ZipWriter::new(File::create(&path).unwrap());
        let o = SimpleFileOptions::default();
        zip.start_file("manifest.json", o).unwrap();
        zip.write_all(br#"{"format":"frederic-coultier-project","version":1,"app":"0"}"#)
            .unwrap();
        zip.start_file("model.scad", o).unwrap();
        zip.write_all(b"cube(1);").unwrap();
        zip.finish().unwrap();
        let p = read_project(&path).unwrap();
        assert_eq!(p.files, vec![SourceFile { name: "model.scad".into(), text: "cube(1);".into() }]);
        assert_eq!(p.chat, json!([]));
        assert_eq!(p.settings, json!({}));
        assert_eq!(p.history, json!([]));
    }
}
