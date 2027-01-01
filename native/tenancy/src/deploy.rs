use crate::ffi::{self, Raw};
use crate::files::{c_text, reason};
use crate::{Error, HostOwner, Status, TenantGuest, TenantLimits, TenantVm, TenantVmHost, VmOwner};
use std::os::unix::ffi::OsStrExt;
use std::path::PathBuf;
use std::ptr::null;
use std::sync::Arc;
use std::time::Duration;

/// Where the `atto-deploy` command finds this process. Only this user can connect.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeployEndpoint {
    /// For `atto-deploy --service NAME`. Several processes can have the same name.
    Service(String),
    /// A socket with this absolute path, in a directory that only this user can enter.
    Socket(PathBuf),
}

/// Keeps promoted versions for the next start of this process.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeployStore {
    pub directory: PathBuf,
    /// Names the build of this process, such as its commit. What was promoted in one build is not used in another.
    pub build: String,
}

struct DeployOwner {
    raw: Raw,
    host: Arc<HostOwner>, // freed after this
}
// As with the other owners.
unsafe impl Send for DeployOwner {}
unsafe impl Sync for DeployOwner {}
impl Drop for DeployOwner {
    fn drop(&mut self) {
        unsafe { ffi::atto_vm_c_deploy_free(self.raw) }
    }
}

/// `atto deploy` for tenants: an operator gives running tenants another guest library, step by step, and back again if it
/// fails. Dropping it removes the socket, and the tenants go on.
///
/// `docs/ATTO_DEPLOY_CONTROL_V1.md` in `atto-source.llvm` says what the operator can do. Which tenants try a version
/// follows from the version and the tenant's name, so it is the same in every process.
pub struct TenantDeploy(DeployOwner);

impl TenantDeploy {
    /// Without a store, the next process starts on its built-in versions.
    pub fn new(
        host: &TenantVmHost,
        endpoint: &DeployEndpoint,
        store: Option<&DeployStore>,
    ) -> Result<Self, Error> {
        let (socket, service) = match endpoint {
            DeployEndpoint::Service(name) => (None, Some(c_text(name.as_bytes())?)),
            DeployEndpoint::Socket(path) => (Some(c_text(path.as_os_str().as_bytes())?), None),
        };
        let directory = store.map(|s| c_text(s.directory.as_os_str().as_bytes()));
        let directory = directory.transpose()?;
        let build = store.map(|s| c_text(s.build.as_bytes())).transpose()?;
        let options = ffi::DeployOptions {
            socket: socket.as_ref().map_or(null(), |text| text.as_ptr()),
            service: service.as_ref().map_or(null(), |text| text.as_ptr()),
            store: directory.as_ref().map_or(null(), |text| text.as_ptr()),
            build: build.as_ref().map_or(null(), |text| text.as_ptr()),
        };
        let (mut status, mut why) = (0, [0u8; 512]);
        let raw = unsafe {
            let length = why.len() as u32;
            ffi::atto_vm_c_deploy_new(
                host.0.raw,
                &options,
                &mut status,
                why.as_mut_ptr().cast(),
                length,
            )
        };
        if raw.is_null() {
            return Err(refused(status, &why));
        }
        let host = host.0.clone();
        Ok(Self(DeployOwner { raw, host }))
    }

    /// A program that tenants run, under the name that the operator gives as `--cohort`. Call this before its first tenant.
    ///
    /// With a store, its tenants start on the version that was promoted last. If that cannot be used, they start on
    /// `built_in`, and the text says why: it is a warning for the log.
    pub fn offer(&self, name: &str, built_in: &TenantGuest) -> Result<Option<String>, Error> {
        let name = c_text(name.as_bytes())?;
        let mut why = [0u8; 512];
        let status = unsafe {
            let length = why.len() as u32;
            ffi::atto_vm_c_deploy_offer(
                self.0.raw,
                name.as_ptr(),
                built_in.0.0,
                why.as_mut_ptr().cast(),
                length,
            )
        };
        match Status::from_code(status) {
            Status::Ok => Ok(reason(&why)),
            _ => Err(refused(status, &why)),
        }
    }

    /// As [`TenantVmHost::open_limited`], with the version of that program that this tenant should run now. Do not use
    /// [`TenantVm::upgrade`] on it.
    pub fn open(
        &self,
        program: &str,
        tenant: &str,
        limits: &TenantLimits,
    ) -> Result<TenantVm, Error> {
        let invalid = |_| Error::Refused(Status::InvalidArgument);
        let program = c_text(program.as_bytes()).map_err(invalid)?;
        let tenant = c_text(tenant.as_bytes()).map_err(invalid)?;
        let mut status = 0;
        let raw = unsafe {
            ffi::atto_vm_c_deploy_open_with(
                self.0.raw,
                program.as_ptr(),
                tenant.as_ptr(),
                &limits.into(),
                &mut status,
            )
        };
        if raw.is_null() {
            return Err(Error::Refused(Status::from_code(status)));
        }
        let host = self.0.host.clone();
        Ok(TenantVm(Arc::new(VmOwner { raw, host })))
    }

    /// Answers one request of the operator, if it comes in that time, and goes on with what is under way. So call it again
    /// and again, from a thread that does nothing else. False if the socket failed.
    ///
    /// A tenant with long turns can hold it up for two seconds.
    pub fn poll(&self, timeout: Duration) -> bool {
        let timeout = u32::try_from(timeout.as_millis()).unwrap_or(u32::MAX);
        unsafe { ffi::atto_vm_c_deploy_poll(self.0.raw, timeout) >= 0 }
    }

    /// With a store: this process is healthy. After three starts without this, promoted versions are not used any more.
    /// False if that could not be written down, or there is no store.
    pub fn started(&self) -> bool {
        let status = unsafe { ffi::atto_vm_c_deploy_started(self.0.raw) };
        Status::from_code(status) == Status::Ok
    }
}

fn refused(status: i32, why: &[u8]) -> Error {
    reason(why).map_or(
        Error::Refused(Status::from_code(status)),
        Error::DeployRefused,
    )
}
