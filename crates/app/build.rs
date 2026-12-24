//! Gives the Windows program its icon and its name. Does nothing on other systems.

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    #[cfg(windows)]
    windows::resources();
}

#[cfg(windows)]
mod windows {
    use std::{env, fs, path::Path};

    pub fn resources() {
        let out = env::var("OUT_DIR").unwrap();
        let out = Path::new(&out);
        let version = env::var("CARGO_PKG_VERSION").unwrap();
        let part = |name: &str| env::var(format!("CARGO_PKG_VERSION_{name}")).unwrap();
        let numbers = [part("MAJOR"), part("MINOR"), part("PATCH"), "0".into()].join(",");
        fs::write(out.join("oxideshelf.ico"), icon()).unwrap();
        let script = format!(
            r#"1 ICON "oxideshelf.ico"
1 VERSIONINFO
FILEVERSION {numbers}
PRODUCTVERSION {numbers}
FILEOS 0x40004
FILETYPE 1
BEGIN
  BLOCK "StringFileInfo"
  BEGIN
    BLOCK "040904b0"
    BEGIN
      VALUE "FileDescription", "Oxideshelf"
      VALUE "ProductName", "Oxideshelf"
      VALUE "FileVersion", "{version}"
      VALUE "ProductVersion", "{version}"
      VALUE "OriginalFilename", "oxideshelf.exe"
    END
  END
  BLOCK "VarFileInfo"
  BEGIN
    VALUE "Translation", 0x409, 1200
  END
END
"#
        );
        let file = out.join("oxideshelf.rc");
        fs::write(&file, script).unwrap();
        embed_resource::compile(&file, embed_resource::NONE)
            .manifest_required()
            .unwrap();
    }

    /// An `.ico` file with the PNG icons of the project as they are.
    fn icon() -> Vec<u8> {
        let images = [48u32, 128, 256].map(|size| {
            let path = format!(
                "../../data/icons/hicolor/{size}x{size}/apps/io.github.memergamer.oxideshelf.png"
            );
            println!("cargo:rerun-if-changed={path}");
            (size, fs::read(&path).unwrap())
        });
        // Reserved, type 1 (icon), number of pictures.
        let mut file = vec![0, 0, 1, 0, images.len() as u8, 0];
        let mut offset = 6 + 16 * images.len() as u32;
        for (size, png) in &images {
            // Width and height (0 means 256), colours, reserved, planes, bits per pixel.
            file.extend([*size as u8, *size as u8, 0, 0, 1, 0, 32, 0]);
            file.extend((png.len() as u32).to_le_bytes());
            file.extend(offset.to_le_bytes());
            offset += png.len() as u32;
        }
        for (_, png) in &images {
            file.extend(png);
        }
        file
    }
}
