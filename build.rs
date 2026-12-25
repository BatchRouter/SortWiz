fn main() {
    println!("cargo:rerun-if-changed=assets/sortwiz.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        winresource::WindowsResource::new()
            .set_icon("assets/sortwiz.ico")
            .set("CompanyName", "BatchRouter")
            .set("ProductName", "SortWiz")
            .set("FileDescription", "SortWiz")
            .compile()
            .expect("compile the Windows icon");
    }
}
