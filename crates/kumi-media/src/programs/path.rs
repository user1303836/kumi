//! Normalizing Windows verbatim (`\\?\`) paths before handing them to external media programs.
//!
//! Rust's `canonicalize` returns Windows verbatim paths (`\\?\C:\...`, `\\?\UNC\server\share\...`),
//! which `ffmpeg`, `ffprobe`, `CreateProcessW`, and other Win32 CLI tools reject (`Invalid argument`).
//! Stripping the verbatim prefix back to a standard Win32 path lets them open the file; for long
//! (`> 260`-char) and non-ASCII UTF-8 paths, `ffmpeg`'s own `get_extended_win32_path`
//! (`libavutil/wchar_filename.h`) converts UTF-8 to UTF-16 and applies extended-length prefixing
//! internally.
//!
//! Only verbatim disk (`\\?\<drive>:\...`) and verbatim UNC (`\\?\UNC\<server>\<share>...`) paths
//! whose components stay unambiguous under Win32 normalization are stripped. Other namespaces
//! (`\\?\Volume{...}\`, `\\?\GLOBALROOT\`, `\\.\`, `\??\`), URLs, and non-Windows paths stay as
//! given.

use std::borrow::Cow;
use std::path::{Path, PathBuf};

/// Strip a Windows verbatim prefix (`\\?\<drive>:\...` -> `<drive>:\...`,
/// `\\?\UNC\<server>\<share>...` -> `\\<server>\<share>...`) when doing so preserves
/// Win32 path identity. Pure and platform-independent so the same logic runs and is
/// tested on macOS, Linux, and Windows.
pub(crate) fn strip_windows_verbatim_prefix(path: &str) -> Cow<'_, str> {
    let Some(rest) = path.strip_prefix(r"\\?\") else {
        return Cow::Borrowed(path);
    };
    let bytes = rest.as_bytes();
    if bytes.len() >= 3 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' && bytes[2] == b'\\' {
        if win32_components_safe(&rest[3..]) {
            return Cow::Borrowed(rest);
        }
        return Cow::Borrowed(path);
    }
    if bytes.len() > 4 && bytes[..4].eq_ignore_ascii_case(br"UNC\") {
        let unc = &rest[4..];
        if let Some((server, after_server)) = unc.split_once('\\') {
            let (share, tail) = match after_server.split_once('\\') {
                Some((share, tail)) => (share, tail),
                None => (after_server, ""),
            };
            if is_valid_unc_label(server) && is_valid_unc_label(share) && win32_components_safe(tail) {
                return Cow::Owned(format!(r"\\{unc}"));
            }
        }
    }
    Cow::Borrowed(path)
}

/// Normalize a path or `file:<path>` argument for `ffmpeg` / `ffprobe`.
/// Leaves URLs (`https://...`), `pipe:0`, and non-verbatim paths untouched.
pub(crate) fn ffmpeg_input_arg(input: &str) -> Cow<'_, str> {
    if let Some(rest) = input.strip_prefix("file:") {
        return match strip_windows_verbatim_prefix(rest) {
            Cow::Borrowed(stripped) if stripped.len() == rest.len() => Cow::Borrowed(input),
            stripped => Cow::Owned(format!("file:{stripped}")),
        };
    }
    strip_windows_verbatim_prefix(input)
}

/// `Path::to_string_lossy` with any safe Windows verbatim prefix stripped for subprocess argv.
pub(crate) fn subprocess_path(path: &Path) -> Cow<'_, str> {
    match path.to_string_lossy() {
        Cow::Borrowed(s) => strip_windows_verbatim_prefix(s),
        Cow::Owned(s) => Cow::Owned(strip_windows_verbatim_prefix(&s).into_owned()),
    }
}

/// Strip a safe Windows verbatim prefix from a `Path` for subprocess working directories / env vars,
/// leaving non-UTF-8 paths untouched.
pub(crate) fn subprocess_path_buf(path: &Path) -> Cow<'_, Path> {
    match path.to_str() {
        Some(s) => match strip_windows_verbatim_prefix(s) {
            Cow::Borrowed(stripped) if stripped.len() == s.len() => Cow::Borrowed(path),
            Cow::Borrowed(stripped) => Cow::Borrowed(Path::new(stripped)),
            Cow::Owned(stripped) => Cow::Owned(PathBuf::from(stripped)),
        },
        None => Cow::Borrowed(path),
    }
}

fn is_valid_unc_label(label: &str) -> bool {
    !label.is_empty() && label != "." && label != ".." && !label.contains('/') && !label.ends_with(['.', ' '])
}

fn win32_components_safe(tail: &str) -> bool {
    if tail.is_empty() {
        return true;
    }
    if tail.starts_with('\\') {
        return false;
    }
    let body = tail.strip_suffix('\\').unwrap_or(tail);
    body.split('\\').all(is_safe_component)
}

fn is_safe_component(component: &str) -> bool {
    is_valid_unc_label(component) && !is_windows_reserved_device_name(component)
}

fn is_windows_reserved_device_name(component: &str) -> bool {
    let stem = component.split(['.', ':']).next().unwrap_or(component).trim_end_matches(' ');
    let bytes = stem.as_bytes();
    match bytes.len() {
        3 => {
            stem.eq_ignore_ascii_case("CON")
                || stem.eq_ignore_ascii_case("PRN")
                || stem.eq_ignore_ascii_case("AUX")
                || stem.eq_ignore_ascii_case("NUL")
        }
        4 => (bytes[..3].eq_ignore_ascii_case(b"COM") || bytes[..3].eq_ignore_ascii_case(b"LPT")) && matches!(bytes[3], b'1'..=b'9'),
        6 => stem.eq_ignore_ascii_case("CONIN$"),
        7 => stem.eq_ignore_ascii_case("CONOUT$"),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_windows_verbatim_disk_and_unc_paths() {
        let cases = [
            (
                r"\\?\C:\Users\hex\Sample Packs\GREENROOM\GRBB\052024\i-am-mclovin.mp3",
                r"C:\Users\hex\Sample Packs\GREENROOM\GRBB\052024\i-am-mclovin.mp3",
            ),
            (r"\\?\c:\track.flac", r"c:\track.flac"),
            (r"\\?\D:\", r"D:\"),
            (r"\\?\D:\Samples\", r"D:\Samples\"),
            (r"\\?\C:\Users\Dr. Dre\v1.2\.hidden.mp3", r"C:\Users\Dr. Dre\v1.2\.hidden.mp3"),
            (r"\\?\C:\dir\console.mp3", r"C:\dir\console.mp3"),
            (r"\\?\C:\dir\conga.wav", r"C:\dir\conga.wav"),
            (r"\\?\C:\dir\com10.flac", r"C:\dir\com10.flac"),
            (r"\\?\C:\dir\lpt0.ogg", r"C:\dir\lpt0.ogg"),
            (r"\\?\C:\dir\foo..bar\01.mp3", r"C:\dir\foo..bar\01.mp3"),
            (r"\\?\C:\dir\ leading-space.mp3", r"C:\dir\ leading-space.mp3"),
            (r"\\?\UNC\server\share\Sample Packs\kick.mp3", r"\\server\share\Sample Packs\kick.mp3"),
            (r"\\?\unc\nas-01\Audio\track.ogg", r"\\nas-01\Audio\track.ogg"),
            (r"\\?\Unc\127.0.0.1\share\song.flac", r"\\127.0.0.1\share\song.flac"),
            (r"\\?\UNC\server\share", r"\\server\share"),
            (r"\\?\UNC\server\share\", r"\\server\share\"),
            (r"\\?\UNC\prn\samples\kick.mp3", r"\\prn\samples\kick.mp3"),
        ];
        for (input, expected) in cases {
            assert_eq!(strip_windows_verbatim_prefix(input), expected, "{input}");
        }
    }

    #[test]
    fn strips_long_over_260_char_and_non_ascii_windows_verbatim_paths() {
        let deep = (0..12).map(|i| format!("nested-sample-pack-folder-{i:02}")).collect::<Vec<_>>().join(r"\");
        let long_disk = format!(r"\\?\C:\Users\producer\{deep}\i-am-mclovin.mp3");
        assert!(long_disk.len() > 260, "len={}", long_disk.len());
        assert_eq!(strip_windows_verbatim_prefix(&long_disk), format!(r"C:\Users\producer\{deep}\i-am-mclovin.mp3"));

        let long_unc = format!(r"\\?\UNC\studio-nas\Library\{deep}\i-am-mclovin.flac");
        assert!(long_unc.len() > 260, "len={}", long_unc.len());
        assert_eq!(strip_windows_verbatim_prefix(&long_unc), format!(r"\\studio-nas\Library\{deep}\i-am-mclovin.flac"));

        let unicode_disk = r"\\?\C:\Users\音楽\Übung\café 🎵\100% Pure (Mix #2).mp3";
        assert_eq!(strip_windows_verbatim_prefix(unicode_disk), r"C:\Users\音楽\Übung\café 🎵\100% Pure (Mix #2).mp3");

        let unicode_unc = r"\\?\UNC\nas\音楽\café.flac";
        assert_eq!(strip_windows_verbatim_prefix(unicode_unc), r"\\nas\音楽\café.flac");

        // Multi-byte UTF-8 immediately after \\?\ must not panic on prefix slicing.
        let unicode_namespace = r"\\?\日本語\track.mp3";
        assert_eq!(strip_windows_verbatim_prefix(unicode_namespace), unicode_namespace);
    }

    #[test]
    fn leaves_non_verbatim_urls_device_namespaces_and_ambiguous_paths_unchanged() {
        let unchanged = [
            "",
            r"C:\Users\hex\i-am-mclovin.mp3",
            "C:/Users/hex/i-am-mclovin.mp3",
            r"\\server\share\kick.mp3",
            "/Users/hex/Sample Packs/kick.mp3",
            "relative/path/kick.mp3",
            "https://example.com/stream.mp4?token=1",
            "pipe:0",
            // Other device / NT / volume namespaces
            r"\\?\Volume{12345678-1234-1234-1234-123456789abc}\kick.mp3",
            r"\\?\GLOBALROOT\Device\HarddiskVolume1\kick.mp3",
            r"\\.\C:\tools\ffmpeg.exe",
            r"\\.\pipe\audio",
            r"\??\C:\Users\hex\kick.mp3",
            // Incomplete / malformed verbatim forms
            r"\\?\",
            r"\\?\C:",
            r"\\?\C:relative.mp3",
            r"\\?\1:\bad.mp3",
            r"\\?\UNC\",
            r"\\?\UNC\server",
            r"\\?\UNC\server\",
            r"\\?\UNC\\share\kick.mp3",
            r"\\?\UNC\server\\kick.mp3",
            r"\\?\UNC\server\share\\",
            r"\\?\C:\\",
            r"\\?\C:\\kick.mp3",
            r"\\?\C:\dir\\kick.mp3",
            r"\\?\C:\dir\\",
            // Components whose Win32 normalization would change the target
            r"\\?\C:\dir\..\other.mp3",
            r"\\?\C:\dir\.\kick.mp3",
            r"\\?\UNC\server\share\..\other.mp3",
            r"\\?\C:\dir/sub\kick.mp3",
            r"\\?\C:\dir.\kick.mp3",
            r"\\?\C:\dir \kick.mp3",
            r"\\?\C:\dir\snare.",
            r"\\?\UNC\server\share.\kick.mp3",
            r"\\?\UNC\server.\share\kick.mp3",
            // Reserved Windows DOS device names
            r"\\?\C:\dir\CON.mp3",
            r"\\?\C:\dir\nul.flac",
            r"\\?\C:\dir\aux .mp3",
            r"\\?\C:\dir\PRN:stream",
            r"\\?\C:\dir\COM1.wav",
            r"\\?\C:\dir\lpt9.ogg",
            r"\\?\C:\dir\CONIN$.mp3",
            r"\\?\C:\dir\CONOUT$.mp3",
            r"\\?\UNC\server\share\NUL.mp3",
        ];
        for path in unchanged {
            let out = strip_windows_verbatim_prefix(path);
            assert!(matches!(out, Cow::Borrowed(_)), "should borrow without allocating: {path}");
            assert_eq!(out, path, "{path}");
        }
    }

    #[test]
    fn ffmpeg_input_arg_normalizes_plain_and_file_prefixed_paths() {
        assert_eq!(ffmpeg_input_arg(r"file:\\?\C:\Users\hex\i-am-mclovin.mp3"), r"file:C:\Users\hex\i-am-mclovin.mp3");
        assert_eq!(ffmpeg_input_arg(r"file:\\?\UNC\server\share\kick.mp3"), r"file:\\server\share\kick.mp3");
        assert_eq!(ffmpeg_input_arg(r"\\?\C:\Users\hex\i-am-mclovin.mp3"), r"C:\Users\hex\i-am-mclovin.mp3");
        assert!(matches!(ffmpeg_input_arg(r"file:C:\Users\hex\i-am-mclovin.mp3"), Cow::Borrowed(_)));
        assert!(matches!(ffmpeg_input_arg("file:/tmp/song.mp3"), Cow::Borrowed(_)));
        assert!(matches!(ffmpeg_input_arg("https://example.com/a.mp4"), Cow::Borrowed(_)));
        assert_eq!(ffmpeg_input_arg(r"file:\\?\C:\dir.\kick.mp3"), r"file:\\?\C:\dir.\kick.mp3");
        assert_eq!(subprocess_path(Path::new(r"\\?\C:\Users\hex\converted.wav")), r"C:\Users\hex\converted.wav");
        assert_eq!(subprocess_path_buf(Path::new(r"\\?\C:\Temp\kumi-audio-1")).as_ref(), Path::new(r"C:\Temp\kumi-audio-1"));
        assert_eq!(subprocess_path_buf(Path::new(r"\\?\UNC\server\share\tmp")).as_ref(), Path::new(r"\\server\share\tmp"));
        assert!(matches!(subprocess_path_buf(Path::new("/tmp/kumi-audio-1")), Cow::Borrowed(_)));
    }
}
