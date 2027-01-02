fn main() {
    println!("cargo:rerun-if-env-changed=TENANT_VM_LIB_DIR");
    let dir = std::env::var("TENANT_VM_LIB_DIR")
        .expect("set TENANT_VM_LIB_DIR to the folder holding libtenantvm");
    println!("cargo:rustc-link-search=native={dir}");
    println!("cargo:rustc-link-arg=-Wl,-rpath,{dir}");
    // A program that uses this crate reads it as DEP_TENANTVM_DIR, to set its own rpath.
    println!("cargo:dir={dir}");
}
