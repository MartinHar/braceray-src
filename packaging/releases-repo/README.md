# Braceray

**X-ray vision for giant JSON.**

Braceray is a free, read-only desktop viewer for Windows and macOS that opens 2 GB+ JSON files
instantly and searches them at disk speed. Files are memory-mapped and never parsed into memory
as a whole, so a 2 GB file does not need 20 GB of RAM.

This repository holds the **downloads** and the **issue tracker**.

## Download

Get the latest version from [Releases](../../releases/latest).

| System | File |
|---|---|
| Windows 10 / 11 (x64) | `Braceray-<version>-windows-x64.zip` |
| macOS 11+ (Apple Silicon and Intel) | `Braceray-<version>-macos-universal.dmg` |
| Linux x64 (unofficial) | `Braceray-<version>-linux-x64.tar.gz` |

The builds are not code-signed, so your system asks once before the first launch:

- **Windows:** extract the zip and run `Braceray.exe` (no installation). If SmartScreen says
  "Windows protected your PC", click **More info**, then **Run anyway**.
- **macOS:** open the dmg and drag **Braceray** to **Applications**. On first launch, if macOS
  can't verify the developer, open *System Settings → Privacy & Security* and click
  **Open Anyway**, or run `xattr -dr com.apple.quarantine /Applications/Braceray.app`.
- **Linux:** the archive contains the `braceray` binary; it needs the usual GTK / X11 / Wayland
  libraries.

Check a download against `SHA256SUMS.txt` from the same release: `shasum -a 256 <file>`
(macOS / Linux) or `Get-FileHash <file>` (PowerShell).

## Features

- Open JSON of any size; the first rows show in well under a second while the index builds in
  the background. Index cache: the second open is instant.
- Validation with exact line and column, tree view and raw view of the whole file, Go to line or
  path.
- Search at disk speed with an exact match count; regex, keys-only / values-only; JSONPath
  queries (RFC 9535).
- Breadcrumbs, copy path (JSONPath, jq, JavaScript, JSON Pointer) and values; bookmarks.
- Works offline. Braceray never sends your data anywhere.

## Problems and ideas

Please [open an issue](../../issues/new). For a crash, the app's crash dialog fills in the
details for you.

## License

Braceray is freeware: free to use for personal and commercial purposes; modifying, reverse
engineering and reselling it are not allowed. Each download includes `LICENSE` (the full terms)
and `THIRD_PARTY_LICENSES.md` (the open-source components it is built with).
