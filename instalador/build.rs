// Icono del instalador (el mismo de liquid-shell).
fn main() {
    println!("cargo:rerun-if-changed=../assets/icono.ico");
    println!("cargo:rerun-if-changed=../assets/liquid-shell.rc");
    let _ = embed_resource::compile("../assets/liquid-shell.rc", embed_resource::NONE);
}
