//! Inspect the linked application as data. This never starts the GUI.
#![cfg(windows)]

use std::ptr;
use windows_sys::Win32::{Foundation::FreeLibrary, System::LibraryLoader::*};

#[test]
fn single_line_edit_controls_get_common_controls_v6() {
    let path: Vec<_> = env!("CARGO_BIN_EXE_hermod")
        .encode_utf16()
        .chain([0])
        .collect();
    // SAFETY: the path is nul-terminated. Map as data, look up the executable
    // manifest (ID 1, RT_MANIFEST), and copy it before unmapping the image.
    let manifest = unsafe {
        let image = LoadLibraryExW(
            path.as_ptr(),
            ptr::null_mut(),
            LOAD_LIBRARY_AS_DATAFILE | LOAD_LIBRARY_AS_IMAGE_RESOURCE,
        );
        assert!(!image.is_null());
        let resource = FindResourceW(
            image,
            ptr::without_provenance(1),
            ptr::without_provenance(24),
        );
        assert!(!resource.is_null(), "hermod.exe needs a manifest");
        let data = LoadResource(image, resource);
        assert!(!data.is_null());
        let bytes = LockResource(data).cast::<u8>();
        assert!(!bytes.is_null());
        let copy =
            std::slice::from_raw_parts(bytes, SizeofResource(image, resource) as usize).to_vec();
        FreeLibrary(image);
        String::from_utf8(copy).unwrap()
    };
    assert!(
        manifest
            .split('>')
            .any(|tag| tag.contains("Microsoft.Windows.Common-Controls")
                && tag.contains("version=\"6.0.0.0\""))
    );
}
