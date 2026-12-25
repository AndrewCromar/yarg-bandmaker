//! Gives the Windows program its icon.

fn main() {
    println!("cargo:rerun-if-changed=../../assets/icon.ico");
    #[cfg(windows)]
    winresource::WindowsResource::new()
        .set_icon("../../assets/icon.ico")
        .set("ProductName", "Bandmaker")
        .set("FileDescription", "Bandmaker")
        .compile()
        .expect("adding the icon");
}
