//! Shared file classification (mod `FileTypes`); the daemon still owns all file access.

/** Unknown extensions are offered to the pager; known binary formats are excluded. */
const BINARY = new Set([
  ".png", ".jpg", ".jpeg", ".gif", ".webp", ".bmp", ".ico", ".tga",
  ".mp3", ".wav", ".ogg", ".flac", ".aac", ".m4a", ".opus",
  ".mp4", ".mkv", ".avi", ".mov", ".webm", ".wmv", ".flv",
  ".pdf", ".ps", ".zip", ".gz", ".tar", ".7z", ".rar", ".xz", ".bz2",
  ".ttf", ".otf", ".woff", ".woff2", ".eot", ".db", ".sqlite", ".sqlite3",
  ".dll", ".so", ".dylib", ".exe", ".bin", ".o", ".a", ".class", ".pyc", ".pyo", ".jar", ".iso", ".img",
]);

function extension(name: string): string {
  const dot = name.lastIndexOf(".");
  return dot < 0 ? "" : name.slice(dot).toLowerCase();
}

/** A name without an extension reads as text. */
export function isText(name: string): boolean {
  const ext = extension(name);
  return !ext || !BINARY.has(ext);
}

export function isMarkdown(name: string): boolean {
  const ext = extension(name);
  return ext === ".md" || ext === ".markdown" || ext === ".mdx";
}

export function isImage(name: string): boolean {
  const ext = extension(name);
  return ext === ".png" || ext === ".jpg" || ext === ".jpeg";
}

export function canView(name: string): boolean {
  return isText(name) || isImage(name);
}

/** Markdown (without a line target) and images use the native reader; text uses the pager. */
export function useNativePreview(name: string, line = 0): boolean {
  return isImage(name) || (line <= 0 && isMarkdown(name));
}
