//! Path-component validation shared by the file name dialog and inline name rows.

/** Why `name` is not one path component, or null (`FileNameDialog.Save`). */
export function fileNameError(name: string): string | null {
  const trimmed = name.trim();
  if (trimmed.length === 0 || trimmed === "." || trimmed === "..") return "Enter a name.";
  if (/[/\\\0]/.test(trimmed)) return "Use one file or folder name.";
  return null;
}
