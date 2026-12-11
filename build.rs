//! Embeds the application icon into the Windows executable. On every other
//! target `embed_resource` does nothing: macOS takes the icon from the app
//! bundle and Linux from the `.desktop` entry (`assets/icons`).

#![forbid(unsafe_code)]

use std::path::Path;

fn main() {
    let icons = Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/icons");
    println!("cargo:rerun-if-changed=assets/icons/netstacks.rc");
    println!("cargo:rerun-if-changed=assets/icons/netstacks.ico");
    if let Err(error) = embed_resource::compile(
        icons.join("netstacks.rc"),
        embed_resource::ParamsIncludeDirs([icons.as_os_str()]),
    )
    .manifest_optional()
    {
        panic!("embedding the Windows icon failed: {error}");
    }
}
