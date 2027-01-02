use crate::TenantActor;
use crate::ffi::{self, Raw};
use std::ffi::{CStr, CString, c_char};
use std::fmt;
use std::ptr::null;

/// A value that is not of its type, a reply that is no frame, or an `actors.json` that does not fit its library.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValueRefused(String);
impl fmt::Display for ValueRefused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for ValueRefused {}

/// The types of a guest's messages, from the `actors.json` next to its library. Turns JSON into messages and replies
/// into JSON. The core does this, so a value looks the same from every host language.
///
/// An enum is `"Case"` or `{"Case": {its fields}}`, an `Option` `"None"` or `{"Some": value}`, and a class an object
/// with all its fields. An `int` can be longer than what a `f64` holds. An `ActorRef` has no JSON, except
/// `{"ActorRef": n}` in the methods that take a list of actors.
pub struct ActorTypes(Raw);
// The core only reads it after it was made.
unsafe impl Send for ActorTypes {}
unsafe impl Sync for ActorTypes {}

impl ActorTypes {
    /// `sha256` is the digest that the library was loaded with. The file of another build is refused.
    pub fn read(actors_json: &str, sha256: &str) -> Result<Self, ValueRefused> {
        let sha256 = c_text(sha256)?;
        let mut types = std::ptr::null_mut();
        output(|to, capacity, length| unsafe {
            ffi::ores_vm_c_types_read(
                actors_json.as_ptr(),
                actors_json.len() as u64,
                sha256.as_ptr(),
                &mut types,
                to,
                capacity,
                length,
            )
        })?;
        Ok(Self(types))
    }

    /// A message for an actor of that kind. The value has to fit exactly one type that the actor receives.
    pub fn message(&self, kind: u32, json: &str) -> Result<Vec<u8>, ValueRefused> {
        self.to_frame(kind, None, json)
    }

    /// The same for an actor that receives several types. `type_name` is a class, an enum, or a type as in
    /// `actors.json`.
    pub fn message_of(
        &self,
        kind: u32,
        type_name: &str,
        json: &str,
    ) -> Result<Vec<u8>, ValueRefused> {
        self.to_frame(kind, Some(&c_text(type_name)?), json)
    }

    /// The arguments of an actor, as a JSON array. They are its first message, if it has any.
    pub fn arguments(&self, kind: u32, json: &str) -> Result<Vec<u8>, ValueRefused> {
        self.to_frame(kind, Some(c"init"), json)
    }

    /// [`Self::message`] in which `{"ActorRef": n}` stands for `actors[n]`, which must be of the right kind, and in the
    /// tenant that the message goes to. This lets the receiver send to that actor, so never pass JSON from someone
    /// else.
    pub fn message_with(
        &self,
        kind: u32,
        json: &str,
        actors: &[&TenantActor],
    ) -> Result<Vec<u8>, ValueRefused> {
        self.to_frame_with(kind, None, json, actors)
    }

    /// [`Self::arguments`], with actors as in [`Self::message_with`].
    pub fn arguments_with(
        &self,
        kind: u32,
        json: &str,
        actors: &[&TenantActor],
    ) -> Result<Vec<u8>, ValueRefused> {
        self.to_frame_with(kind, Some(c"init"), json, actors)
    }

    /// What an actor of that kind replied. An actor that answers nothing has empty replies, and they have no JSON.
    pub fn reply(&self, kind: u32, reply: &[u8]) -> Result<String, ValueRefused> {
        let (from, size) = (reply.as_ptr(), reply.len() as u64);
        let json = output(|to, capacity, length| unsafe {
            ffi::ores_vm_c_from_frame(self.0, kind, from, size, to, capacity, length)
        })?;
        String::from_utf8(json).map_err(|_| ValueRefused("the reply is not UTF-8".into()))
    }

    pub(crate) fn raw(&self) -> Raw {
        self.0
    }

    fn to_frame_with(
        &self,
        kind: u32,
        type_name: Option<&CStr>,
        json: &str,
        actors: &[&TenantActor],
    ) -> Result<Vec<u8>, ValueRefused> {
        let type_name: *const c_char = type_name.map_or(null(), CStr::as_ptr);
        let (from, size) = (json.as_ptr(), json.len() as u64);
        let actors: Vec<Raw> = actors.iter().map(|actor| actor.0.raw).collect();
        let (list, count) = (actors.as_ptr(), actors.len() as u32);
        output(|to, capacity, length| unsafe {
            ffi::ores_vm_c_to_frame_with(
                self.0, kind, type_name, from, size, list, count, to, capacity, length,
            )
        })
    }

    fn to_frame(
        &self,
        kind: u32,
        type_name: Option<&CStr>,
        json: &str,
    ) -> Result<Vec<u8>, ValueRefused> {
        let type_name: *const c_char = type_name.map_or(null(), CStr::as_ptr);
        let (from, size) = (json.as_ptr(), json.len() as u64);
        output(|to, capacity, length| unsafe {
            ffi::ores_vm_c_to_frame(self.0, kind, type_name, from, size, to, capacity, length)
        })
    }
}
impl Drop for ActorTypes {
    fn drop(&mut self) {
        unsafe { ffi::ores_vm_c_types_free(self.0) }
    }
}

fn c_text(text: &str) -> Result<CString, ValueRefused> {
    CString::new(text).map_err(|_| ValueRefused("a name holds a NUL".into()))
}

/// Calls the core, with more room if its output did not fit.
fn output(mut call: impl FnMut(*mut u8, u64, *mut u64) -> i32) -> Result<Vec<u8>, ValueRefused> {
    let mut bytes = vec![0; 1024];
    loop {
        let mut length = 0;
        let result = call(bytes.as_mut_ptr(), bytes.len() as u64, &mut length);
        let length = usize::try_from(length).expect("a length in memory");
        if result == 2 {
            bytes.resize(length, 0);
            continue;
        }
        bytes.truncate(length);
        return match result {
            0 => Ok(bytes),
            _ => Err(ValueRefused(String::from_utf8_lossy(&bytes).into_owned())),
        };
    }
}
