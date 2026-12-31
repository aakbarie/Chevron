//! Keeps keys in the keychain of a Mac.
//!
//! macOS encrypts them with the user's password, and gives them only to the program that put them there. For
//! others it asks the user first. After an update Chevron is another program in its eyes, so it asks once more.
//! Somebody who answers “Allow” instead of “Always Allow” would be asked at every look. So Chevron remembers what
//! it has read until the entry changes, and to see that needs no permission. While the question is open, whoever
//! needs a key waits. So Chevron reads all of them in the background when it starts, and drawing only asks `has`.

use std::collections::HashMap;
use std::ffi::c_void;
use std::ptr::{null, null_mut};
use std::sync::{LazyLock, Mutex, MutexGuard, PoisonError};

type Ref = *const c_void;

const UTF8: u32 = 0x0800_0100;
/// What the system answers if there is no such key.
const NOT_FOUND: i32 = -25300;

/// What was read, and when the entry had last changed. The key is missing if the user did not allow it.
static READ: LazyLock<Mutex<HashMap<String, (f64, Option<String>)>>> = LazyLock::new(Default::default);

/// Held while the user may be asked, so that two threads don't ask about the same key. `READ` is never held that long.
static ASKING: Mutex<()> = Mutex::new(());

#[repr(C)]
struct Callbacks([usize; 6]);

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    static kCFTypeDictionaryKeyCallBacks: Callbacks;
    static kCFTypeDictionaryValueCallBacks: Callbacks;
    static kCFBooleanTrue: Ref;
    fn CFStringCreateWithBytes(allocator: Ref, bytes: *const u8, length: isize, encoding: u32, external: u8) -> Ref;
    fn CFDataCreate(allocator: Ref, bytes: *const u8, length: isize) -> Ref;
    fn CFDataGetBytePtr(data: Ref) -> *const u8;
    fn CFDataGetLength(data: Ref) -> isize;
    fn CFDictionaryCreate(allocator: Ref, keys: *const Ref, values: *const Ref, count: isize, for_keys: *const Callbacks, for_values: *const Callbacks) -> Ref;
    fn CFDictionaryGetValue(dictionary: Ref, key: Ref) -> Ref;
    fn CFDateGetAbsoluteTime(date: Ref) -> f64;
    fn CFRelease(object: Ref);
}

#[link(name = "Security", kind = "framework")]
unsafe extern "C" {
    static kSecClass: Ref;
    static kSecClassGenericPassword: Ref;
    static kSecAttrService: Ref;
    static kSecAttrAccount: Ref;
    static kSecValueData: Ref;
    static kSecReturnData: Ref;
    static kSecReturnAttributes: Ref;
    static kSecAttrModificationDate: Ref;
    fn SecItemAdd(what: Ref, result: *mut Ref) -> i32;
    fn SecItemCopyMatching(what: Ref, result: *mut Ref) -> i32;
    fn SecItemUpdate(what: Ref, change: Ref) -> i32;
    fn SecItemDelete(what: Ref) -> i32;
}

/// Something that the system made for us. It goes back by itself.
struct Own(Ref);

impl Drop for Own {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: we got it from a function that hands it over, and give it back only here.
            unsafe { CFRelease(self.0) };
        }
    }
}

fn text(text: &str) -> Own {
    // SAFETY: the bytes are there for the whole call, and the system copies them.
    Own(unsafe { CFStringCreateWithBytes(null(), text.as_ptr(), text.len() as isize, UTF8, 0) })
}

fn data(bytes: &[u8]) -> Own {
    // SAFETY: as above.
    Own(unsafe { CFDataCreate(null(), bytes.as_ptr(), bytes.len() as isize) })
}

fn list(pairs: &[(Ref, Ref)]) -> Own {
    let (keys, values): (Vec<Ref>, Vec<Ref>) = pairs.iter().copied().unzip();
    // SAFETY: both lists are as long as stated, and the dictionary keeps what is in it alive by itself.
    Own(unsafe { CFDictionaryCreate(null(), keys.as_ptr(), values.as_ptr(), pairs.len() as isize, &kCFTypeDictionaryKeyCallBacks, &kCFTypeDictionaryValueCallBacks) })
}

/// Do something with the entry for a key, which has this name in the keychain.
fn with<T>(target: &str, more: &[(Ref, Ref)], act: impl FnOnce(Ref) -> T) -> T {
    let (service, account) = (text(target), text("API key"));
    // SAFETY: these are constants of the system.
    let mut pairs = unsafe { vec![(kSecClass, kSecClassGenericPassword), (kSecAttrService, service.0), (kSecAttrAccount, account.0)] };
    pairs.extend(more);
    act(list(&pairs).0)
}

fn known() -> MutexGuard<'static, HashMap<String, (f64, Option<String>)>> {
    READ.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What was read before, if the entry is still the same.
fn as_before(target: &str, date: f64) -> Option<Option<String>> {
    known().get(target).filter(|(then, _)| *then == date).map(|(_, key)| key.clone())
}

/// Ask for a part of the entry.
fn look(target: &str, wish: Ref) -> Option<Own> {
    let mut found: Ref = null();
    // SAFETY: the system fills in the pointer only when it returns something, and `Own` gives that back.
    let result = with(target, &[(wish, unsafe { kCFBooleanTrue })], |entry| unsafe { SecItemCopyMatching(entry, &mut found) });
    let found = Own(found);
    (result == 0 && !found.0.is_null()).then_some(found)
}

/// When the entry was last changed. `None` if there is none. This never asks the user.
fn changed(target: &str) -> Option<f64> {
    // SAFETY: the date belongs to the list, which lives until the end.
    unsafe {
        let list = look(target, kSecReturnAttributes)?;
        let date = CFDictionaryGetValue(list.0, kSecAttrModificationDate);
        Some(if date.is_null() { 0.0 } else { CFDateGetAbsoluteTime(date) })
    }
}

fn read(target: &str) -> Option<String> {
    // SAFETY: the bytes are copied while `found` is there.
    unsafe {
        let found = look(target, kSecReturnData)?;
        let size = CFDataGetLength(found.0) as usize;
        let bytes = if size == 0 { Vec::new() } else { std::slice::from_raw_parts(CFDataGetBytePtr(found.0), size).to_vec() };
        String::from_utf8(bytes).ok()
    }
}

pub fn keep(target: &str, key: &str) -> Result<(), String> {
    known().remove(target);
    let secret = data(key.as_bytes());
    // SAFETY: every object lives until the call returns, and nothing is handed back.
    let result = unsafe {
        let value = (kSecValueData, secret.0);
        // An entry that is there already keeps what the user has allowed for it.
        match with(target, &[], |entry| SecItemUpdate(entry, list(&[value]).0)) {
            NOT_FOUND => with(target, &[value], |entry| SecItemAdd(entry, null_mut())),
            other => other,
        }
    };
    if result != 0 {
        return Err(format!("Your Mac could not keep the key in its keychain (error {result})."));
    }
    if let Some(date) = changed(target) {
        known().insert(target.to_owned(), (date, Some(key.to_owned())));
    }
    Ok(())
}

pub fn find(target: &str) -> Option<String> {
    let Some(date) = changed(target) else {
        known().remove(target);
        return None;
    };
    if let Some(key) = as_before(target, date) {
        return key;
    }
    let _asking = ASKING.lock().unwrap_or_else(PoisonError::into_inner);
    // Somebody else may have asked in the meantime.
    if let Some(key) = as_before(target, date) {
        return key;
    }
    let key = read(target);
    known().insert(target.to_owned(), (date, key.clone()));
    key
}

/// Whether there is a key that Chevron may use, as far as it has looked. This asks nobody and never waits.
pub fn has(target: &str) -> bool {
    known().get(target).is_some_and(|(_, key)| key.as_ref().is_some_and(|k| !k.is_empty()))
}

pub fn forget(target: &str) {
    known().remove(target);
    // SAFETY: the entry lives until the call returns.
    with(target, &[], |entry| unsafe { SecItemDelete(entry) });
}

/// Puts a made-up key into the real keychain, and takes it out again.
#[cfg(test)]
#[test]
#[ignore = "uses the real keychain"]
fn a_key_is_really_kept_and_forgotten() {
    let target = "Chevron: test";
    assert!(!has(target));
    keep(target, "not a real key ü").unwrap();
    assert!(has(target));
    assert_eq!(find(target).as_deref(), Some("not a real key ü"));
    let long = "not a real key ü ".repeat(400);
    keep(target, &long).unwrap();
    assert_eq!(find(target), Some(long.clone()), "a new key counts at once");
    // Another program changes it, for example Chevron in a second window.
    known().insert(target.into(), (1.0, Some("an old one".into())));
    assert_eq!(find(target), Some(long.clone()));
    // The user has not answered yet, and the window still draws.
    known().clear();
    let open = ASKING.lock().unwrap();
    let waits = std::thread::spawn(move || find(target));
    std::thread::sleep(std::time::Duration::from_millis(50));
    assert!(!waits.is_finished() && !has(target));
    drop(open);
    assert_eq!(waits.join().unwrap(), Some(long.clone()));
    assert!(has(target));
    let start = std::time::Instant::now();
    (0..100).for_each(|_| assert_eq!(find(target).as_ref(), Some(&long)));
    println!("a look takes {:?}", start.elapsed() / 100);
    forget(target);
    assert_eq!((find(target), has(target)), (None, false));
}
