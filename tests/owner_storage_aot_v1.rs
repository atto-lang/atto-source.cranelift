#![cfg(all(target_os = "linux", target_arch = "x86_64", target_endian = "little"))]
#![allow(dead_code)]
#[path = "../src/layout.rs"]
mod layout;
#[path = "../src/owner_storage_v1.rs"]
mod owner_storage_v1;
use layout::{AddressWidth, LayoutMode, ScalarField};
use owner_storage_v1::{Error, Field, OwnerStorage, Schema, Value};
use std::{ffi::CString, os::unix::ffi::OsStrExt, process::Command};
type Kernel = unsafe extern "C" fn(*mut u8, u64) -> u64;

#[test]
fn actual_aot_machine_code_writes_same_owner_and_rejects_wrong_authority() {
    let dir = std::env::temp_dir().join(format!("atto-owned-aot-{}", std::process::id()));
    std::fs::create_dir(&dir).unwrap();
    struct Cleanup(std::path::PathBuf);
    impl Drop for Cleanup {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    let _cleanup = Cleanup(dir.clone());
    let obj = dir.join("owner.o");
    let so = dir.join("owner.so");
    std::fs::write(
        &obj,
        orescranelift::owner_storage_aot_v1::emit_object().unwrap(),
    )
    .unwrap();
    assert!(
        Command::new("cc")
            .arg("-shared")
            .arg("-o")
            .arg(&so)
            .arg(&obj)
            .status()
            .unwrap()
            .success()
    );
    let path = CString::new(so.as_os_str().as_bytes()).unwrap();
    let handle = unsafe { libc::dlopen(path.as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL) };
    assert!(!handle.is_null());
    struct Library(*mut libc::c_void);
    impl Drop for Library {
        fn drop(&mut self) {
            unsafe {
                libc::dlclose(self.0);
            }
        }
    }
    let library = Library(handle);
    let kernels: Vec<Kernel> = [
        "atto_owner_cell_i64_v1",
        "atto_owner_cell_bool_v1",
        "atto_owner_cell_f64_bits_v1",
    ]
    .iter()
    .map(|name| {
        let symbol = CString::new(*name).unwrap();
        let p = unsafe { libc::dlsym(library.0, symbol.as_ptr()) };
        assert!(!p.is_null());
        unsafe { std::mem::transmute::<*mut libc::c_void, Kernel>(p) }
    })
    .collect();
    let schema = Schema {
        nominal: "Particle".into(),
        exported: false,
        fields: vec![
            Field {
                name: "id".into(),
                kind: ScalarField::I64,
                mutable: true,
            },
            Field {
                name: "enabled".into(),
                kind: ScalarField::Bool,
                mutable: true,
            },
            Field {
                name: "weight".into(),
                kind: ScalarField::F64,
                mutable: true,
            },
            Field {
                name: "immutable".into(),
                kind: ScalarField::I64,
                mutable: false,
            },
        ],
    };
    let mut calls = 0;
    for mode in [
        LayoutMode::Aos,
        LayoutMode::Soa,
        LayoutMode::AoSoa { lanes: 4 },
    ] {
        let mut owner = OwnerStorage::new(schema.clone(), 5, mode, AddressWidth::Bits64).unwrap();
        for i in 0..5 {
            owner
                .append(
                    i + 1,
                    i,
                    &[
                        Value::I64(11),
                        Value::Bool(false),
                        Value::F64Bits(0),
                        Value::I64(12),
                    ],
                )
                .unwrap();
        }
        for i in 0..5 {
            let row = owner.row(i, 6).unwrap();
            let values = [
                Value::I64(-42),
                Value::Bool(i % 2 == 0),
                Value::F64Bits(
                    [
                        0x7ff8_0000_0000_0042,
                        0x8000_0000_0000_0000,
                        1,
                        0x7ff0_0000_0000_0000,
                        0x7ff0_0000_0000_0042,
                    ][i as usize],
                ),
            ];
            for (field, value) in values.into_iter().enumerate() {
                {
                    let mut lease = owner.write_lease(row, field).unwrap();
                    // SAFETY: fixed exact object emitted above, matching kernel
                    // index and typed lease; library and exclusive cell live
                    // across the synchronous call. No arbitrary guest code.
                    assert_eq!(
                        unsafe { lease.invoke_test_kernel(kernels[field], value) },
                        Ok(value)
                    );
                }
                assert_eq!(owner.read_lease(row, field).unwrap().read(), value);
                calls += 1;
            }
            assert!(matches!(owner.write_lease(row, 3), Err(Error::Immutable)));
            assert_eq!(owner.read_lease(row, 3).unwrap().read(), Value::I64(12));
            assert!(matches!(owner.row(i, 5), Err(Error::Stale)));
        }
        assert!(matches!(owner.row(5, 6), Err(Error::Bounds)));
    }
    assert_eq!(calls, 45);
    println!("CRANELIFT_OWNER_AOT_PASS calls={calls} layouts=3 scalar_kinds=3 same_owner=true");
}
