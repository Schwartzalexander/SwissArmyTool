fn main() {
    println!("cargo:rerun-if-changed=assets/SwissArmyTool.ico");
    if std::env::var("CARGO_CFG_WINDOWS").is_ok() {
        let mut res = winres::WindowsResource::new();
        res.set_icon("assets/SwissArmyTool.ico");
        res.set("FileDescription", "Swiss Army Tool");
        res.set("ProductName", "Swiss Army Tool");
        res.compile().expect("failed to embed Windows icon");
    }
}
