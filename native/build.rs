//! Gives the program its name and icon in Windows: in the Task Manager, on the taskbar and next to the file.

fn main() {
    #[cfg(windows)]
    {
        const ICON: &str = "../src-tauri/icons/icon.ico";
        println!("cargo:rerun-if-changed=build.rs");
        println!("cargo:rerun-if-changed={ICON}");
        let mut resource = tauri_winres::WindowsResource::new();
        resource.set_icon(ICON).set("FileDescription", "Luna IRC").set("ProductName", "Luna IRC");
        resource.compile().expect("the name and the icon could not be added");
    }
}
