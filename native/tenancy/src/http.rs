use crate::ffi::{self, Raw};
use crate::files::{c_text, granted};
use crate::{ActorTypes, Error, HostOwner, TenantActor, TenantVm, TenantVmHost};
use std::ffi::{CString, c_char};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::ptr::null;
use std::sync::Arc;
use std::time::Duration;

/// Which web servers may be called: `None` for none, or a list as in `"example.com,*.example.org:443,[2001:db8::1]:80"`.
/// Deny wins over allow.
///
/// `"*"` and names reach only public addresses. One of this machine or of a private network has to be allowed by address as
/// well, or as `"localhost"`, in every scope of the grant.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct HttpScopes {
    pub allow: Option<String>,
    pub deny: Option<String>,
}

/// The web servers that one tenant can call. Each of the six scopes has to allow a call, and none may deny it. They are
/// those of [`FileGrant`](crate::FileGrant).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HttpGrant {
    pub host: HttpScopes,
    pub artifact: HttpScopes,
    pub launch: HttpScopes,
    pub tenant: HttpScopes,
    pub actor: HttpScopes,
    pub delegation: HttpScopes,
    /// Calls at once. One more fails.
    pub max_open: u32,
    /// For a whole call.
    pub timeout: Duration,
    /// Of an answer. Never more than 1 MiB.
    pub max_body_bytes: u64,
}
impl HttpGrant {
    /// The same scopes six times, for who decides all of this alone. 4 calls at once, 10 seconds and 1 MiB for each.
    pub fn new(scopes: HttpScopes) -> Self {
        Self {
            host: scopes.clone(),
            artifact: scopes.clone(),
            launch: scopes.clone(),
            tenant: scopes.clone(),
            actor: scopes.clone(),
            delegation: scopes,
            max_open: 4,
            timeout: Duration::from_secs(10),
            max_body_bytes: 1 << 20,
        }
    }
}

struct HttpOwner {
    raw: Raw,
    _host: Arc<HostOwner>, // freed after this
}
// As with the other owners.
unsafe impl Send for HttpOwner {}
unsafe impl Sync for HttpOwner {}
impl Drop for HttpOwner {
    fn drop(&mut self) {
        unsafe { ffi::ores_vm_c_http_free(self.raw) }
    }
}

/// Calls web servers for tenants. Keep it for as long as they need it: dropping it ends the calls that are under way, and
/// after that nobody answers them.
///
/// `TenantVmHttp.hpp` in `atto-source.llvm` says which messages an actor needs for this.
pub struct TenantHttp(HttpOwner);

impl TenantHttp {
    /// Whether the core was built with TLS. Without it, every `https` call fails.
    pub fn has_tls() -> bool {
        unsafe { ffi::ores_vm_c_http_has_tls() != 0 }
    }

    /// `lookups` names can be looked up at once, for all tenants. `ca_file` has the certificates to trust, in PEM, in place
    /// of the system's.
    pub fn new(host: &TenantVmHost, lookups: u32, ca_file: Option<&Path>) -> Result<Self, Error> {
        let ca_file = ca_file.map(|file| c_text(file.as_os_str().as_bytes()));
        let ca_file = ca_file.transpose()?;
        let ca_file = ca_file.as_ref().map_or(null(), |file| file.as_ptr());
        let mut why = [0u8; 512];
        let raw = unsafe {
            let length = why.len() as u32;
            ffi::ores_vm_c_http_new(
                host.0.raw,
                lookups,
                ca_file,
                why.as_mut_ptr().cast(),
                length,
            )
        };
        if raw.is_null() {
            return Err(
                crate::files::reason(&why).map_or(Error::HostNotStarted, Error::GrantRefused)
            );
        }
        let _host = host.0.clone();
        Ok(Self(HttpOwner { raw, _host }))
    }

    /// Starts an actor of that kind in the tenant, as [`TenantFiles::open`](crate::TenantFiles::open) does.
    pub fn open(
        &self,
        vm: &TenantVm,
        kind: u32,
        types: &ActorTypes,
        grant: &HttpGrant,
    ) -> Result<TenantActor, Error> {
        let scopes = [
            &grant.host,
            &grant.artifact,
            &grant.launch,
            &grant.tenant,
            &grant.actor,
            &grant.delegation,
        ];
        let mut texts: Vec<Option<CString>> = Vec::new(); // what the pointers below point into
        for scope in scopes.iter().flat_map(|s| [&s.allow, &s.deny]) {
            texts.push(scope.as_ref().map(|s| c_text(s.as_bytes())).transpose()?);
        }
        let at = |i: usize| -> *const c_char { texts[i].as_ref().map_or(null(), |s| s.as_ptr()) };
        let timeout = grant.timeout.as_millis().try_into().unwrap_or(u32::MAX);
        if grant.max_open == 0 || timeout == 0 || grant.max_body_bytes == 0 {
            return Err(Error::GrantRefused(
                "the grant allows no call at all".into(),
            ));
        }
        let raw_grant = ffi::HttpGrant {
            ceilings: std::array::from_fn(|i| std::array::from_fn(|j| at(2 * i + j))),
            max_open: grant.max_open,
            timeout_ms: timeout,
            max_body_bytes: grant.max_body_bytes,
        };
        granted(vm, |status, why, length| unsafe {
            ffi::ores_vm_c_http_open(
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
