//! macOS 上读钥匙串里信的根证书，Security、CoreFoundation 两个框架用到时才 `dlopen`（MC-4，2026-12-08 帮手一百六十三）。
//!
//! **为什么。** 原来照旧程序用 `rustls-native-certs`（经 `security-framework`、`core-foundation`），程序在链接时就链上这两个框架：
//! 不管读不读钥匙串，进程一起来系统就把它们连同它们拉进来的一串系统库装好、初始化，写脏的页算在 `phys_footprint` 里。在 Mac Studio
//! （macOS 26.6）上量的：只链 libSystem 的空程序 992 kB，多链这两个框架 1520 kB。读钥匙串早就挪到了短命的子进程里（KC-1），对话进程
//! 本来一次都不调它们，白白多背这 0.5 MB。改成要读时才 `dlopen`：对话进程不再装它们，读钥匙串的子进程（和退回在进程里读的那一路）
//! 照旧读得到。
//!
//! **读法**照 `rustls-native-certs` 0.8.5 的 `macos.rs`（和 `security-framework` 3.7 的 `trust_settings.rs`）逐条搬：依次读用户、
//! 管理员、系统三处的信任设置（同一张证书前面的说了算）；一张证书的设置里，策略名字不是 `sslServer` 的跳过，结果是「未指定」「无效」的
//! 跳过，第一条有结果的说了算，一条都没有的当「信为根」；最后只留「信为根」「当根信」的。读一处出错的跳过这一处，读一张的设置出错的
//! 跳过这一张（同它把错记下、接着读）。
//!
//! 只用 `dlopen`、`dlsym` 和这两个框架的 C 接口（`Security/SecTrustSettings.h`、`SecCertificate.h`、`CoreFoundation`）；拿到的对象
//! 照「Copy/Create 的要放、Get 的不放」放掉。

use std::ffi::{CStr, c_char, c_void};

const SECURITY: &CStr = c"/System/Library/Frameworks/Security.framework/Security";
const CORE_FOUNDATION: &CStr =
    c"/System/Library/Frameworks/CoreFoundation.framework/CoreFoundation";

/// 三处信任设置：用户、管理员、系统（`kSecTrustSettingsDomainUser` 等），先读的说了算。
const DOMAINS: [u32; 3] = [0, 1, 2];
/// `errSecSuccess`、`errSecNoTrustSettings`。
const SUCCESS: i32 = 0;
const NO_TRUST_SETTINGS: i32 = -25263;
/// `kSecTrustSettingsResult…`：信为根、当根信、拒绝（另有「未指定」4，和无效的一样接着看下一条）。
const TRUST_ROOT: i64 = 1;
const TRUST_AS_ROOT: i64 = 2;
const DENY: i64 = 3;
/// `kCFNumberSInt64Type`、`kCFStringEncodingUTF8`。
const SINT64: isize = 4;
const UTF8: u32 = 0x0800_0100;

type Ref = *const c_void;

/// 用到的那几个函数（`dlsym` 找来的）。各字段的签名照系统框架的头文件。
struct Api {
    /// SAFETY: `OSStatus SecTrustSettingsCopyCertificates(SecTrustSettingsDomain, CFArrayRef *)`。
    copy_certificates: unsafe extern "C" fn(u32, *mut Ref) -> i32,
    /// SAFETY: `OSStatus SecTrustSettingsCopyTrustSettings(SecCertificateRef, SecTrustSettingsDomain, CFArrayRef *)`。
    copy_trust_settings: unsafe extern "C" fn(Ref, u32, *mut Ref) -> i32,
    /// SAFETY: `CFDataRef SecCertificateCopyData(SecCertificateRef)`。
    certificate_data: unsafe extern "C" fn(Ref) -> Ref,
    /// SAFETY: `CFIndex CFArrayGetCount(CFArrayRef)`。
    array_count: unsafe extern "C" fn(Ref) -> isize,
    /// SAFETY: `const void *CFArrayGetValueAtIndex(CFArrayRef, CFIndex)`。
    array_at: unsafe extern "C" fn(Ref, isize) -> Ref,
    /// SAFETY: `const UInt8 *CFDataGetBytePtr(CFDataRef)`。
    data_bytes: unsafe extern "C" fn(Ref) -> *const u8,
    /// SAFETY: `CFIndex CFDataGetLength(CFDataRef)`。
    data_length: unsafe extern "C" fn(Ref) -> isize,
    /// SAFETY: `const void *CFDictionaryGetValue(CFDictionaryRef, const void *)`。
    dictionary_value: unsafe extern "C" fn(Ref, Ref) -> Ref,
    /// SAFETY: `Boolean CFNumberGetValue(CFNumberRef, CFNumberType, void *)`。
    number_value: unsafe extern "C" fn(Ref, isize, *mut c_void) -> u8,
    /// SAFETY: `CFStringRef CFStringCreateWithCString(CFAllocatorRef, const char *, CFStringEncoding)`。
    string_create: unsafe extern "C" fn(Ref, *const c_char, u32) -> Ref,
    /// SAFETY: `Boolean CFEqual(CFTypeRef, CFTypeRef)`。
    equal: unsafe extern "C" fn(Ref, Ref) -> u8,
    /// SAFETY: `void CFRelease(CFTypeRef)`。
    release: unsafe extern "C" fn(Ref),
}

/// 找一个符号；找不到的是空指针。
fn symbol(library: *mut c_void, name: &CStr) -> *mut c_void {
    // SAFETY: `library` 是 `dlopen` 交回的、没关过的句柄，`name` 是以零结尾的字符串；`dlsym` 只查表。
    #[allow(unsafe_code, reason = "见上面的 SAFETY")]
    let found = unsafe { libc::dlsym(library, name.as_ptr()) };
    found
}

/// 打开一个系统框架；打不开的是空指针。打开了的不关（进程里只读一次，读完子进程就退）。
fn open(path: &CStr) -> *mut c_void {
    // SAFETY: `path` 是以零结尾的系统框架路径；`dlopen` 装载、初始化这个框架，交回句柄或空指针。
    #[allow(unsafe_code, reason = "见上面的 SAFETY")]
    let handle = unsafe { libc::dlopen(path.as_ptr(), libc::RTLD_LAZY | libc::RTLD_LOCAL) };
    handle
}

impl Api {
    fn load() -> Option<Api> {
        let security = open(SECURITY);
        let core = open(CORE_FOUNDATION);
        if security.is_null() || core.is_null() {
            return None;
        }
        macro_rules! find {
            ($library:expr, $name:literal) => {{
                let found = symbol($library, $name);
                if found.is_null() {
                    return None;
                }
                // SAFETY: 这个符号是系统框架导出的函数，签名照它的头文件写在 [`Api`] 里（各字段上面的说明）；指针不是空的，
                // 函数指针和数据指针一样大。
                #[allow(unsafe_code, reason = "见上面的 SAFETY")]
                #[allow(clippy::missing_transmute_annotations, reason = "类型由字段定")]
                let function = unsafe { std::mem::transmute::<*mut c_void, _>(found) };
                function
            }};
        }
        Some(Api {
            copy_certificates: find!(security, c"SecTrustSettingsCopyCertificates"),
            copy_trust_settings: find!(security, c"SecTrustSettingsCopyTrustSettings"),
            certificate_data: find!(security, c"SecCertificateCopyData"),
            array_count: find!(core, c"CFArrayGetCount"),
            array_at: find!(core, c"CFArrayGetValueAtIndex"),
            data_bytes: find!(core, c"CFDataGetBytePtr"),
            data_length: find!(core, c"CFDataGetLength"),
            dictionary_value: find!(core, c"CFDictionaryGetValue"),
            number_value: find!(core, c"CFNumberGetValue"),
            string_create: find!(core, c"CFStringCreateWithCString"),
            equal: find!(core, c"CFEqual"),
            release: find!(core, c"CFRelease"),
        })
    }
}

/// 一个要放掉的 Core Foundation 对象（Copy、Create 来的）。
struct Owned<'a>(Ref, &'a Api);

impl Drop for Owned<'_> {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: `self.0` 是 Copy、Create 交回的、这里独有的一个引用，只放这一次。
            #[allow(unsafe_code, reason = "见上面的 SAFETY")]
            unsafe {
                (self.1.release)(self.0);
            }
        }
    }
}

impl Api {
    /// `text` 的 `CFString`。
    fn string(&self, text: &CStr) -> Owned<'_> {
        // SAFETY: 分配器给空指针是用默认的；`text` 以零结尾，照 UTF-8 解。交回新建的对象或空指针。
        #[allow(unsafe_code, reason = "见上面的 SAFETY")]
        let made = unsafe { (self.string_create)(std::ptr::null(), text.as_ptr(), UTF8) };
        Owned(made, self)
    }

    /// 数组里的几个（Get：不放）。
    fn items(&self, array: Ref) -> Vec<Ref> {
        if array.is_null() {
            return Vec::new();
        }
        // SAFETY: `array` 是活着的 `CFArray`；下标在 0 到个数之间。
        #[allow(unsafe_code, reason = "见上面的 SAFETY")]
        let items = unsafe {
            let count = (self.array_count)(array);
            (0..count).map(|i| (self.array_at)(array, i)).collect()
        };
        items
    }

    /// 一张证书的 DER。
    fn der(&self, certificate: Ref) -> Option<Vec<u8>> {
        // SAFETY: `certificate` 是信任设置交回的数组里活着的 `SecCertificate`；交回的 `CFData` 由 [`Owned`] 放掉。
        #[allow(unsafe_code, reason = "见上面的 SAFETY")]
        let data = Owned(unsafe { (self.certificate_data)(certificate) }, self);
        if data.0.is_null() {
            return None;
        }
        // SAFETY: `data.0` 是活着的 `CFData`，字节指针和长度在它放掉以前有效；这里当场拷出来。
        #[allow(unsafe_code, reason = "见上面的 SAFETY")]
        let bytes = unsafe {
            let at = (self.data_bytes)(data.0);
            let len = usize::try_from((self.data_length)(data.0)).ok()?;
            if at.is_null() {
                return None;
            }
            std::slice::from_raw_parts(at, len).to_vec()
        };
        Some(bytes)
    }

    /// 这张证书在 `domain` 里给 TLS 服务器的信任设置（`tls_trust_settings_for_certificate`）：`Err` 是读不了，`Ok(None)` 是一条
    /// 有结果的都没有。
    fn trust(&self, certificate: Ref, domain: u32, keys: &Keys) -> Result<Option<i64>, ()> {
        let mut array: Ref = std::ptr::null();
        // SAFETY: `certificate` 是活着的 `SecCertificate`；`array` 交回时归这里放（[`Owned`]）。
        #[allow(unsafe_code, reason = "见上面的 SAFETY")]
        let status = unsafe { (self.copy_trust_settings)(certificate, domain, &raw mut array) };
        let array = Owned(array, self);
        if status != SUCCESS {
            return Err(());
        }
        for settings in self.items(array.0) {
            // SAFETY: `settings` 是数组里活着的 `CFDictionary`，键是活着的 `CFString`；交回的值是 Get 来的（不放）或空指针。
            #[allow(unsafe_code, reason = "见上面的 SAFETY")]
            let (name, result) = unsafe {
                (
                    (self.dictionary_value)(settings, keys.policy_name.0),
                    (self.dictionary_value)(settings, keys.result.0),
                )
            };
            // SAFETY: 两个都是活着的 `CFString`。
            #[allow(unsafe_code, reason = "见上面的 SAFETY")]
            let other_policy =
                !name.is_null() && unsafe { (self.equal)(name, keys.ssl_server.0) } == 0;
            if other_policy {
                continue;
            }
            let mut value: i64 = TRUST_ROOT;
            if !result.is_null() {
                let mut read: i64 = 0;
                // SAFETY: `result` 是活着的 `CFNumber`；照 64 位整数读进 `read`（8 字节、对齐）。
                #[allow(unsafe_code, reason = "见上面的 SAFETY")]
                let ok = unsafe { (self.number_value)(result, SINT64, (&raw mut read).cast()) };
                if ok != 0 {
                    value = read;
                }
            }
            // 未指定、无效的（含超出范围的）接着看下一条。
            if matches!(value, TRUST_ROOT | TRUST_AS_ROOT | DENY) {
                return Ok(Some(value));
            }
        }
        Ok(None)
    }
}

/// 比对用的三个字。
struct Keys<'a> {
    policy_name: Owned<'a>,
    result: Owned<'a>,
    ssl_server: Owned<'a>,
}

/// 钥匙串里给 TLS 当根信的证书（DER）。两个框架打不开、要用的函数找不到的交回 `None`；读到零张的交回空的。
pub fn trusted_roots() -> Option<Vec<Vec<u8>>> {
    let api = Api::load()?;
    let keys = Keys {
        policy_name: api.string(c"kSecTrustSettingsPolicyName"),
        result: api.string(c"kSecTrustSettingsResult"),
        ssl_server: api.string(c"sslServer"),
    };
    if keys.policy_name.0.is_null() || keys.result.0.is_null() || keys.ssl_server.0.is_null() {
        return None;
    }
    // 同一张证书只认头一处（用户先于管理员先于系统），照它的结果。
    let mut seen: Vec<(Vec<u8>, i64)> = Vec::new();
    for domain in DOMAINS {
        let mut array: Ref = std::ptr::null();
        // SAFETY: `array` 交回时归这里放（[`Owned`]）；`domain` 是头文件里的三个值之一。
        #[allow(unsafe_code, reason = "见上面的 SAFETY")]
        let status = unsafe { (api.copy_certificates)(domain, &raw mut array) };
        let array = Owned(array, &api);
        if status == NO_TRUST_SETTINGS || status != SUCCESS {
            continue;
        }
        for certificate in api.items(array.0) {
            let Some(der) = api.der(certificate) else {
                continue;
            };
            let Ok(trusted) = api.trust(certificate, domain, &keys) else {
                continue;
            };
            if !seen.iter().any(|(have, _)| *have == der) {
                seen.push((der, trusted.unwrap_or(TRUST_ROOT)));
            }
        }
    }
    Some(
        seen.into_iter()
            .filter(|(_, trusted)| matches!(*trusted, TRUST_ROOT | TRUST_AS_ROOT))
            .map(|(der, _)| der)
            .collect(),
    )
}
