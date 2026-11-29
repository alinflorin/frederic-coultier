# Shared by the three external-program wrappers (pasted in front of each by external.rs).
import os, struct

_SRC = os.environ["CAD_SRC"]
_OUT = os.environ["CAD_OUT"]
_ERR = os.environ["CAD_ERR"]
_ECHO = os.environ["CAD_ECHO"]
_echoes = []


def _print(*args, **kwargs):
    _echoes.append(" ".join(str(a) for a in args))


def _stl(triangles):
    """Binary STL bytes of triangles given as ((x, y, z), (x, y, z), (x, y, z))."""
    out = [b"\0" * 80, struct.pack("<I", len(triangles))]
    for t in triangles:
        out.append(struct.pack("<12fH", 0, 0, 0, *(float(c) for p in t for c in p), 0))
    return b"".join(out)


def _finish(triangles, failure=None):
    with open(_ECHO, "w", encoding="utf-8") as f:
        f.write("\n".join(_echoes))
    if failure is not None:
        line = ""
        tb = failure.__traceback__
        while tb is not None:
            if tb.tb_frame.f_code.co_filename == "script":
                line = str(tb.tb_lineno)
            tb = tb.tb_next
        if isinstance(failure, SyntaxError) and failure.filename == "script" and failure.lineno:
            line = str(failure.lineno)
        with open(_ERR, "w", encoding="utf-8") as f:
            f.write(line + "\n" + type(failure).__name__ + ": " + str(failure))
        open(_OUT + ".done", "w").close()
        return
    with open(_OUT, "wb") as f:
        f.write(_stl(triangles))
    open(_OUT + ".done", "w").close()


def _run(scope):
    with open(_SRC, encoding="utf-8") as f:
        source = f.read()
    exec(compile(source, "script", "exec"), scope)
