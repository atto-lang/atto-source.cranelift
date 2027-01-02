use crate::ffi::{self, Raw};
use crate::{
    ActorOwner, ActorTypes, Error, HostOwner, Status, TenantActor, TenantVm, TenantVmHost,
};
use std::ffi::{CString, c_char};
use std::os::unix::ffi::OsStrExt;
use std::path::PathBuf;
use std::ptr::null;
use std::sync::Arc;

/// What may be read and written. Each is `None` for nothing, `"*"` for everything beneath the root, or a folder or file
/// beneath it, as in `"data/in"`. Deny wins over allow, and ignores case. On macOS, a deny has to be ASCII, and while
/// one applies, every path that is not ASCII is refused.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct FileScopes {
    pub allow_read: Option<String>,
    pub allow_write: Option<String>,
    pub deny_read: Option<String>,
    pub deny_write: Option<String>,
}

/// The files that one tenant can reach. Each of the six scopes has to allow an operation, and none may deny it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileGrant {
    /// An absolute path, and no symbolic link. The tenant's paths are relative to it, and cannot leave it.
    pub root: PathBuf,
    /// What this process allows any tenant.
    pub host: FileScopes,
    /// What the guest was built for.
    pub artifact: FileScopes,
    /// What this launch asks for.
    pub launch: FileScopes,
    pub tenant: FileScopes,
    pub actor: FileScopes,
    /// What the actor was lent by whoever started it.
    pub delegation: FileScopes,
    /// In all, so that a tenant cannot fill the disk.
    pub max_written_bytes: u64,
}
impl FileGrant {
    /// The same scopes six times, for who decides all of this alone. 64 MiB may be written.
    pub fn new(root: impl Into<PathBuf>, scopes: FileScopes) -> Self {
        Self {
            root: root.into(),
            host: scopes.clone(),
            artifact: scopes.clone(),
            launch: scopes.clone(),
            tenant: scopes.clone(),
            actor: scopes.clone(),
            delegation: scopes,
            max_written_bytes: 64 << 20,
        }
    }
}

/// C would cut a text at a NUL, and then it would allow something else.
pub(crate) fn c_text(text: &[u8]) -> Result<CString, Error> {
    CString::new(text).map_err(|_| Error::GrantRefused("a text holds a NUL".into()))
}
/// What the core says in its buffer, if anything.
pub(crate) fn reason(why: &[u8]) -> Option<String> {
    let length = why.iter().position(|&byte| byte == 0)?;
    (length > 0).then(|| String::from_utf8_lossy(&why[..length]).into_owned())
}
/// The actor that `open` starts. It gets the places for a status and for a reason, and the length of the latter.
pub(crate) fn granted(
    vm: &TenantVm,
    open: impl FnOnce(*mut i32, *mut c_char, u32) -> Raw,
) -> Result<TenantActor, Error> {
    let (mut status, mut why) = (0, [0u8; 512]);
    let raw = open(&mut status, why.as_mut_ptr().cast(), why.len() as u32);
    if raw.is_null() {
        let refused = Error::Refused(Status::from_code(status));
        return Err(reason(&why).map_or(refused, Error::GrantRefused));
    }
    let vm = vm.0.clone();
    Ok(TenantActor(ActorOwner { raw, vm }))
}

struct FilesOwner {
    raw: Raw,
    _host: Arc<HostOwner>, // freed after this
}
// As with the other owners.
unsafe impl Send for FilesOwner {}
unsafe impl Sync for FilesOwner {}
impl Drop for FilesOwner {
    fn drop(&mut self) {
        unsafe { ffi::ores_vm_c_files_free(self.raw) }
    }
}

/// Reads and writes files for tenants. Keep it for as long as they need it: after it is dropped, nobody answers them,
/// and a tenant that still has a request open never ends by [`TenantVm::begin_shutdown`].
///
/// `TenantVmFiles.hpp` in `atto-source.llvm` says which messages an actor needs for this.
pub struct TenantFiles(FilesOwner);

impl TenantFiles {
    /// These threads do the work for all tenants. Each tenant gets one of them at most for each grant.
    pub fn new(host: &TenantVmHost, threads: u32) -> Result<Self, Error> {
        let raw = unsafe { ffi::ores_vm_c_files_new(host.0.raw, threads) };
        if raw.is_null() {
            return Err(Error::HostNotStarted);
        }
        let _host = host.0.clone();
        Ok(Self(FilesOwner { raw, _host }))
    }

    /// Starts an actor of that kind in the tenant. None of its guest code runs: this service answers its messages.
    /// Nothing in the tenant can use it until an actor is told about it, with [`ActorTypes::arguments_with`] or
    /// [`ActorTypes::message_with`]. [`TenantActor::stop`] takes the grant back.
    pub fn open(
        &self,
        vm: &TenantVm,
        kind: u32,
        types: &ActorTypes,
        grant: &FileGrant,
    ) -> Result<TenantActor, Error> {
        let root = c_text(grant.root.as_os_str().as_bytes())?;
        let mut texts = Vec::new(); // what the pointers below point into
        let scopes = [
            &grant.host,
            &grant.artifact,
            &grant.launch,
            &grant.tenant,
            &grant.actor,
            &grant.delegation,
        ];
        for s in scopes {
            for scope in [&s.allow_read, &s.allow_write, &s.deny_read, &s.deny_write] {
                let scope = scope.as_ref().map(|scope| c_text(scope.as_bytes()));
                texts.push(scope.transpose()?);
            }
        }
        let at = |i: usize| -> *const c_char { texts[i].as_ref().map_or(null(), |s| s.as_ptr()) };
        let raw_grant = ffi::FileGrant {
            root: root.as_ptr(),
            ceilings: std::array::from_fn(|i| std::array::from_fn(|j| at(4 * i + j))),
            max_written_bytes: grant.max_written_bytes,
        };
        granted(vm, |status, why, length| unsafe {
            ffi::ores_vm_c_files_open(
                self.0.raw,
                vm.0.raw,
                kind,
                types.raw(),
                &raw_grant,
                status,
                why,
                length,
            )
        })
    }
}
