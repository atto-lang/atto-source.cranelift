fn main() {
    let dir = std::env::var("DEP_TENANTVM_DIR").expect("atto-tenancy sets this");
    println!("cargo:rustc-link-arg=-Wl,-rpath,{dir}");
}
