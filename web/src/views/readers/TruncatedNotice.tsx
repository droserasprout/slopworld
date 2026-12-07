/** Shown over a file the daemon served only in part. */
export function TruncatedNotice() {
  return (
    <p class="reader-notice" role="status">
      This file is larger than 8 MiB. Showing its first 8 MiB, read-only.
    </p>
  );
}
