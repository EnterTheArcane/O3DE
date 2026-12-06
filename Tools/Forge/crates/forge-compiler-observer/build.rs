// SPDX-License-Identifier: Apache-2.0 OR MIT

fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        // The Detours import-table entry refers to the helper by ordinal.
        println!("cargo:rustc-link-arg-cdylib=/EXPORT:ForgeDetourHelper,@1");
    }
}
