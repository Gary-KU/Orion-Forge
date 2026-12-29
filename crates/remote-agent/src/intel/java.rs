//! Android full-stack Java, Kotlin, AIDL/HIDL, and JNI indexing primitives.
//!
//! Tier 1 (zero-build): `imports`, `syntax`, `roots`, `fallback`.
//! Tier 2 (cross-layer): `jni_to_cpp`, `cpp_to_jni`, `aidl`.
//! Tier 3 (JDT LS / Soong): `classpath`, `jvm_tune`.

#[allow(dead_code)]
pub mod aidl;
#[allow(dead_code)]
pub mod classpath;
#[allow(dead_code)]
pub mod coords;
#[allow(dead_code)]
pub mod cpp_to_jni;
pub mod dispatch;
#[allow(dead_code)]
pub mod fallback;
#[allow(dead_code)]
pub mod imports;
#[allow(dead_code)]
pub mod jni_to_cpp;
#[allow(dead_code)]
pub mod jvm_tune;
#[allow(dead_code)]
pub mod roots;
#[allow(dead_code)]
pub mod syntax;
#[cfg(test)]
mod tests;
