//! Gives the Windows programs their icon, which Explorer, the Start menu and
//! the taskbar read from the program file itself.
//!
//! `assets/icon.svg` is the drawing, and fills its square: an empty margin
//! makes it smaller on the taskbar than the icons beside it.
//! `assets/icon.png` is made from it at 512 pixels, which the window shows
//! in its corner, and `assets/icon.ico` at the sizes Windows asks for.

fn main() {
    println!("cargo:rerun-if-changed=assets/icon.ico");
    #[cfg(windows)]
    if std::env::var_os("CARGO_CFG_WINDOWS").is_some() {
        winresource::WindowsResource::new()
            .set_icon("assets/icon.ico")
            .compile()
            .expect("the icon cannot be put into the program");
    }
}
