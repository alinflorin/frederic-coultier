import { defineConfig } from "vitest/config";

// only the app's own tests (not the ones inside src-tauri/target or node_modules)
export default defineConfig({ test: { include: ["src/**/*.test.ts"] } });
