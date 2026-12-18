//! Writes a Windows shortcut (`.lnk`) without the shell's COM interfaces.
//!
//! The format is "Shell Link Binary File Format" ([MS-SHLLINK]). The shortcut holds the full path
//! of the program (in the link information, in ANSI and in Unicode), the folder to start it in
//! and a name. It has no item list and no icon of its own: Windows shows the icon of the program.

const HEADER_SIZE: u32 = 0x4C;
/// `00021401-0000-0000-C000-000000000046`, in the byte order of the file.
const LINK_CLSID: [u8; 16] = [
    0x01, 0x14, 0x02, 0x00, 0x00, 0x00, 0x00, 0x00, 0xC0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x46,
];
const HAS_LINK_INFO: u32 = 1 << 1;
const HAS_NAME: u32 = 1 << 2;
const HAS_WORKING_DIR: u32 = 1 << 4;
const IS_UNICODE: u32 = 1 << 7;
const FILE_ATTRIBUTE_ARCHIVE: u32 = 0x20;
const SW_SHOWNORMAL: u32 = 1;
const DRIVE_FIXED: u32 = 3;
/// The link information with the offsets of the Unicode strings: the header is 36 bytes long.
const LINK_INFO_HEADER_SIZE: u32 = 0x24;
const MAX_STRING_CHARS: usize = 1024;

fn put_u32(out: &mut Vec<u8>, value: u32) {
    out.extend_from_slice(&value.to_le_bytes());
}

/// The text as ANSI for the old fields of the format. A character outside ASCII becomes `?`;
/// Windows reads the Unicode copy instead.
fn ansi(text: &str) -> Vec<u8> {
    let mut bytes: Vec<u8> = text
        .chars()
        .map(|c| {
            if c.is_ascii() && c != '\0' {
                c as u8
            } else {
                b'?'
            }
        })
        .collect();
    bytes.push(0);
    bytes
}

fn utf16_nul(text: &str) -> Vec<u8> {
    let mut bytes: Vec<u8> = text.encode_utf16().flat_map(u16::to_le_bytes).collect();
    bytes.extend_from_slice(&[0, 0]);
    bytes
}

/// A counted string of the string data: the number of characters, then the characters.
fn counted(out: &mut Vec<u8>, text: &str) {
    let units: Vec<u16> = text.encode_utf16().collect();
    out.extend_from_slice(&u16::try_from(units.len()).unwrap_or(u16::MAX).to_le_bytes());
    out.extend(units.into_iter().flat_map(u16::to_le_bytes));
}

fn link_info(target: &str) -> Vec<u8> {
    let volume_label = ansi("");
    let volume_id_size = 16 + volume_label.len() as u32;
    let base_ansi = ansi(target);
    let suffix_ansi = ansi("");
    let base_unicode = utf16_nul(target);
    let suffix_unicode = utf16_nul("");

    let volume_offset = LINK_INFO_HEADER_SIZE;
    let base_offset = volume_offset + volume_id_size;
    let suffix_offset = base_offset + base_ansi.len() as u32;
    let base_unicode_offset = suffix_offset + suffix_ansi.len() as u32;
    let suffix_unicode_offset = base_unicode_offset + base_unicode.len() as u32;
    let total = suffix_unicode_offset + suffix_unicode.len() as u32;

    let mut out = Vec::with_capacity(total as usize);
    put_u32(&mut out, total);
    put_u32(&mut out, LINK_INFO_HEADER_SIZE);
    put_u32(&mut out, 1); // VolumeIDAndLocalBasePath
    put_u32(&mut out, volume_offset);
    put_u32(&mut out, base_offset);
    put_u32(&mut out, 0); // no network location
    put_u32(&mut out, suffix_offset);
    put_u32(&mut out, base_unicode_offset);
    put_u32(&mut out, suffix_unicode_offset);
    // The volume: a fixed drive without a serial number or a label.
    put_u32(&mut out, volume_id_size);
    put_u32(&mut out, DRIVE_FIXED);
    put_u32(&mut out, 0);
    put_u32(&mut out, 16);
    out.extend_from_slice(&volume_label);
    out.extend_from_slice(&base_ansi);
    out.extend_from_slice(&suffix_ansi);
    out.extend_from_slice(&base_unicode);
    out.extend_from_slice(&suffix_unicode);
    debug_assert_eq!(out.len(), total as usize);
    out
}

/// The bytes of a shortcut to `target`, an absolute path of a program. `working_dir` is the
/// folder the program starts in and `name` the text that Windows shows as the comment.
/// `None` when a path has a character the file cannot hold, or is too long.
pub(crate) fn shortcut_bytes(target: &str, working_dir: &str, name: &str) -> Option<Vec<u8>> {
    let too_long = |text: &str| text.encode_utf16().count() > MAX_STRING_CHARS;
    let bad_path = |text: &str| text.is_empty() || text.contains('\0') || too_long(text);
    if bad_path(target) || bad_path(working_dir) || name.contains('\0') || too_long(name) {
        return None;
    }
    let mut out = Vec::with_capacity(512);
    put_u32(&mut out, HEADER_SIZE);
    out.extend_from_slice(&LINK_CLSID);
    put_u32(
        &mut out,
        HAS_LINK_INFO | HAS_NAME | HAS_WORKING_DIR | IS_UNICODE,
    );
    put_u32(&mut out, FILE_ATTRIBUTE_ARCHIVE);
    out.extend_from_slice(&[0; 24]); // creation, access and write time
    put_u32(&mut out, 0); // size of the target
    put_u32(&mut out, 0); // icon index
    put_u32(&mut out, SW_SHOWNORMAL);
    out.extend_from_slice(&[0; 2 + 2 + 4 + 4]); // hot key and reserved fields
    debug_assert_eq!(out.len(), HEADER_SIZE as usize);
    out.extend_from_slice(&link_info(target));
    counted(&mut out, name);
    counted(&mut out, working_dir);
    put_u32(&mut out, 0); // the end of the extra data
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn u32_at(bytes: &[u8], at: usize) -> u32 {
        u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap())
    }
    fn u16_at(bytes: &[u8], at: usize) -> usize {
        usize::from(u16::from_le_bytes(bytes[at..at + 2].try_into().unwrap()))
    }
    fn utf16_at(bytes: &[u8], at: usize, count: usize) -> String {
        let units: Vec<u16> = bytes[at..at + count * 2]
            .chunks(2)
            .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
            .collect();
        String::from_utf16(&units).unwrap()
    }
    fn c_string(bytes: &[u8], at: usize) -> &[u8] {
        let end = bytes[at..].iter().position(|b| *b == 0).unwrap();
        &bytes[at..at + end]
    }

    const TARGET: &str = r"C:\Users\Sam\AppData\Local\Oxideshelf\apps\sample\current\Sample.exe";
    const FOLDER: &str = r"C:\Users\Sam\AppData\Local\Oxideshelf\apps\sample\current";

    /// Reads the file back the way the format describes it.
    struct Parsed {
        flags: u32,
        base_ansi: Vec<u8>,
        base_unicode: String,
        name: String,
        working_dir: String,
        end: usize,
    }
    fn parse(bytes: &[u8]) -> Parsed {
        assert_eq!(u32_at(bytes, 0), 0x4C);
        assert_eq!(bytes[4..20], LINK_CLSID);
        let flags = u32_at(bytes, 20);
        let info = 0x4C;
        let info_size = u32_at(bytes, info) as usize;
        assert_eq!(u32_at(bytes, info + 4), 0x24);
        assert_eq!(u32_at(bytes, info + 8), 1);
        let base = info + u32_at(bytes, info + 16) as usize;
        let base_unicode = info + u32_at(bytes, info + 28) as usize;
        let units = c_string_utf16(bytes, base_unicode);
        let after_info = info + info_size;
        let name_len = u16_at(bytes, after_info);
        let name = utf16_at(bytes, after_info + 2, name_len);
        let dir_at = after_info + 2 + name_len * 2;
        let dir_len = u16_at(bytes, dir_at);
        let working_dir = utf16_at(bytes, dir_at + 2, dir_len);
        Parsed {
            flags,
            base_ansi: c_string(bytes, base).to_vec(),
            base_unicode: units,
            name,
            working_dir,
            end: dir_at + 2 + dir_len * 2,
        }
    }
    fn c_string_utf16(bytes: &[u8], at: usize) -> String {
        let mut units = Vec::new();
        let mut pos = at;
        loop {
            let unit = u16::from_le_bytes([bytes[pos], bytes[pos + 1]]);
            if unit == 0 {
                break;
            }
            units.push(unit);
            pos += 2;
        }
        String::from_utf16(&units).unwrap()
    }

    #[test]
    fn the_shortcut_holds_the_program_the_folder_and_the_name() {
        let bytes = shortcut_bytes(TARGET, FOLDER, "Sample Client").unwrap();
        let parsed = parse(&bytes);
        assert_eq!(parsed.flags, 0x96);
        assert_eq!(parsed.base_ansi, TARGET.as_bytes());
        assert_eq!(parsed.base_unicode, TARGET);
        assert_eq!(parsed.name, "Sample Client");
        assert_eq!(parsed.working_dir, FOLDER);
        // Only the end of the extra data follows.
        assert_eq!(bytes.len(), parsed.end + 4);
        assert_eq!(u32_at(&bytes, parsed.end), 0);
    }

    #[test]
    fn a_path_outside_ascii_keeps_its_unicode_copy() {
        let target = r"C:\Users\Zoë\AppData\Local\Oxideshelf\apps\x\current\日本語.exe";
        let bytes = shortcut_bytes(target, r"C:\Users\Zoë", "名前").unwrap();
        let parsed = parse(&bytes);
        assert_eq!(parsed.base_unicode, target);
        assert!(parsed.base_ansi.contains(&b'?'));
        assert_eq!(parsed.name, "名前");
        assert_eq!(parsed.working_dir, r"C:\Users\Zoë");
    }

    #[test]
    fn a_path_that_cannot_be_stored_gives_no_shortcut() {
        assert!(shortcut_bytes("", FOLDER, "x").is_none());
        assert!(shortcut_bytes(TARGET, "", "x").is_none());
        assert!(shortcut_bytes("C:\\a\0b.exe", FOLDER, "x").is_none());
        assert!(shortcut_bytes(TARGET, FOLDER, "a\0b").is_none());
        let long = format!("C:\\{}", "a".repeat(2000));
        assert!(shortcut_bytes(&long, FOLDER, "x").is_none());
    }

    #[test]
    fn the_same_input_gives_the_same_bytes() {
        assert_eq!(
            shortcut_bytes(TARGET, FOLDER, "x"),
            shortcut_bytes(TARGET, FOLDER, "x")
        );
    }
}
