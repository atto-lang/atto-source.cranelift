//! Runs tenant VMs inside this process, on the core that every Atto backend shares (`libtenantvm`, from
//! `atto-source.llvm`). Guests run on the core's own threads and only see their own memory.
//!
//! Every type here may be used from any thread. A tenant keeps its host running, and an actor keeps its tenant's
//! handle, so they can be dropped in any order.
mod deploy;
mod ffi;
mod files;
mod http;
mod turn;
mod types;

pub use deploy::{DeployEndpoint, DeployStore, TenantDeploy};
use ffi::Raw;
pub use files::{FileGrant, FileScopes, TenantFiles};
pub use http::{HttpGrant, HttpScopes, TenantHttp};
use std::ffi::CString;
use std::fmt;
use std::sync::{Arc, OnceLock};
use std::time::Duration;
use turn::Queue;
pub use turn::TenantTurn;
pub use types::{ActorTypes, ValueRefused};

const REQUIRED_API_VERSION: u32 = 12;

macro_rules! codes {
    ($(#[$doc:meta])* $name:ident { $($(#[$about:meta])* $variant:ident = $code:literal),+ $(,)? }) => {
        $(#[$doc])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub enum $name {
            $($(#[$about])* $variant,)+
            /// A code that is newer than this crate.
            Unknown(i32),
        }
        impl $name {
            fn from_code(code: i32) -> Self {
                match code { $($code => Self::$variant,)+ other => Self::Unknown(other) }
            }
        }
        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                fmt::Debug::fmt(self, f)
            }
        }
    };
}
codes! {
    /// How a request to the core ended. The numbers are frozen in `TenantVmCApi.h`.
    Status {
        Ok = 0, InvalidArgument = 1, DuplicateTenant = 2, TenantQuota = 3, HeapQuota = 4, OutOfAddressSpace = 5,
        StaleHandle = 6, ForeignHandle = 7, NotRunning = 8, Busy = 9, PayloadTooLarge = 10, ActorQuota = 11,
        UnknownActor = 12, ActorStopping = 13, MailboxFull = 14, HeapBudget = 15, BadKind = 16, GuestError = 17,
        ReplyTooLarge = 18, TenantFailed = 19, HostClosed = 20, SignalHandlerLost = 21, ActorRestarted = 22,
        ActorTerminated = 23, ConfidentialComputeUnavailable = 24, NoContract = 25, InterfaceChanged = 26,
        StateChanged = 27,
    }
}
codes! {
    /// Why a tenant ended. Frozen like [`Status`].
    End {
        None = 0, MemoryFault = 1, WildAccess = 2, StackOverflow = 3, Trap = 4, TurnDeadline = 5, CpuBudget = 6,
        HostKill = 7, HostClosed = 8,
    }
}

codes! {
    /// What can run on the other hardware thread of a core while a guest runs on it. Two such threads share caches, so one can
    /// measure what the other does.
    BesideGuests {
        /// The host was not asked to prevent it.
        NotAsked = 0,
        /// Nothing.
        Nothing = 1,
        /// This machine shows no core with two hardware threads. A virtual machine may hide that it has them.
        NotNeeded = 2,
        /// Anything, and the system cannot prevent it.
        Unavailable = 3,
    }
}

/// Whether the other hardware thread of a core stays idle while a guest runs. Linux 5.14 and later can do it, at the price of
/// throughput.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CoreScheduling {
    #[default]
    Off,
    /// [`TenantVmHost::beside_guests`] says whether it worked.
    IfPossible,
    /// The host does not start if it would be [`BesideGuests::Unavailable`].
    Required,
}

codes! {
    /// What a processor learned about branches from one tenant can steer what it runs ahead of time for the next one.
    Predictors {
        /// The host was not asked to prevent it.
        NotAsked = 0,
        /// The processor forgets it before another tenant runs there.
        Flushed = 1,
        /// There is no kernel module, no permission to use it, or fewer free cores than carriers.
        Unavailable = 3,
    }
}

/// Whether a processor forgets what it learned about branches between two tenants. This needs Linux with the kernel module in
/// `tools/tenant-vm/kernel` of `atto-source.llvm`, and a free core for each carrier.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PredictorFlush {
    #[default]
    Off,
    /// [`TenantVmHost::predictors`] says whether it worked.
    IfPossible,
    /// The host does not start if it would be [`Predictors::Unavailable`].
    Required,
}

/// Who vouches for a guest. The default is the one that is refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum GuestTrust {
    /// Code from a tenant that nobody here reviewed. Refused until the Spectre tests and an outside security review
    /// have passed.
    #[default]
    Untrusted,
    /// The operator reviewed this exact library. The core still confines it.
    Reviewed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// The library is older than this crate needs.
    CoreTooOld(u32),
    /// Too few carriers or tenants, the core could not start its threads, or [`CoreScheduling::Required`] or
    /// [`PredictorFlush::Required`] is not possible.
    HostNotStarted,
    UntrustedGuest,
    /// The file is not a guest library with that SHA-256.
    NotThatGuest,
    /// A grant that is not valid, or for an actor that takes no such requests. Says why.
    GrantRefused(String),
    /// The endpoint for `atto-deploy`, its store or the name of a program cannot be used. Says why.
    DeployRefused(String),
    /// The core refused.
    Refused(Status),
}
impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::CoreTooOld(version) => write!(
                f,
                "libtenantvm has API version {version}, and version {REQUIRED_API_VERSION} is needed"
            ),
            Self::HostNotStarted => f.write_str("the tenant-VM core could not start"),
            Self::UntrustedGuest => f.write_str(
                "untrusted guests are refused until the tenant-VM core has passed its security review",
            ),
            Self::NotThatGuest => f.write_str("not a guest library with that SHA-256"),
            Self::GrantRefused(why) | Self::DeployRefused(why) => f.write_str(why),
            Self::Refused(status) => write!(f, "the tenant-VM core refused: {status}"),
        }
    }
}
impl std::error::Error for Error {}

/// A turn that gave no reply.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CallError {
    pub status: Status,
    /// For [`Status::ReplyTooLarge`], the size the reply buffer needs. The turn has already run.
    pub needed: usize,
}
impl fmt::Display for CallError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "the turn failed: {}", self.status)
    }
}
impl std::error::Error for CallError {}

/// What one tenant may use. A tenant at a limit gets the status that is named with it. Zero is refused, except where
/// it has a meaning below.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TenantLimits {
    /// Memory of all its actors: [`Status::HeapBudget`].
    pub heap_bytes: u64,
    /// Memory of this process that its waiting messages may hold: [`Status::Busy`].
    pub max_queued_bytes: u64,
    /// Turn time over its whole life, 0 for no limit. Then it ends, with [`End::CpuBudget`].
    pub cpu_budget_ms: u64,
    /// Alive at once: [`Status::ActorQuota`].
    pub max_actors: u32,
    /// Messages that wait for one actor: [`Status::MailboxFull`].
    pub mailbox_capacity: u32,
    /// Messages that wait in the whole tenant: [`Status::Busy`].
    pub max_inflight: u32,
    /// Threads that it can hold at once. More turns wait.
    pub max_parallel_turns: u32,
    /// One message: [`Status::PayloadTooLarge`].
    pub max_payload_bytes: u32,
    /// One reply: [`Status::ReplyTooLarge`].
    pub max_reply_bytes: u32,
    /// CPU time of one turn.
    pub turn_deadline_ms: u32,
    /// Restarts of one actor within the window, 0 for none. Then it ends: [`Status::ActorTerminated`].
    pub restart_budget: u32,
    pub restart_window_ms: u32,
    /// The wait before its next turn, which doubles with each failure in the window. 0 for none.
    pub restart_backoff_ms: u32,
    /// Stack of one turn, so that an actor runs out at the same depth on every host. Then the turn fails and the actor
    /// restarts. Calls into the host are included and reserve 256 KiB. From 320 KiB to somewhat less than 8 MiB, or 0
    /// for all that a thread has.
    pub actor_stack_bytes: u32,
}
impl Default for TenantLimits {
    /// The core's own defaults.
    fn default() -> Self {
        let mut options = ffi::OpenOptions::default();
        unsafe { ffi::atto_vm_c_default_open_options(&mut options) };
        options.into()
    }
}

/// What one tenant has used. The first six only grow. After the tenant has ended they are final, and the others are 0.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[repr(C)] // OresVmCUsage
pub struct TenantUsage {
    pub turns: u64,
    /// How long its turns held a thread. This is elapsed time, so it includes waiting for a busy CPU.
    pub turn_ns: u64,
    pub actor_restarts: u64,
    /// Actors that spent their restart budget.
    pub actors_terminated: u64,
    /// Messages that a restart lost where no caller could be told.
    pub mail_lost: u64,
    /// Messages that waited for an actor that was terminated.
    pub mail_abandoned: u64,
    /// Memory taken from the system at this moment.
    pub committed_bytes: u64,
    /// The part of it that was given to actors.
    pub used_bytes: u64,
    pub live_actors: u64,
    pub waiting_messages: u64,
}
const _: () = assert!(size_of::<ffi::OpenOptions>() == 96 && size_of::<TenantUsage>() == 80);

/// What an upgrade did.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[repr(C)] // the start of AttoVmCUpgrade
pub struct Upgraded {
    /// 1 for the guest that the tenant was opened with, and one more with each upgrade.
    pub code_generation: u64,
    /// Actors that now run the new code.
    pub switched: u64,
    /// Actors without state to take over, as `main`. They run the old code until they end.
    pub left: u64,
}

/// An upgrade that did not happen. The tenant goes on with the code it had.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UpgradeRefused {
    pub status: Status,
    /// For [`Status::InterfaceChanged`] and [`Status::StateChanged`], the first actor kind in the way.
    pub kind: Option<u32>,
}
impl fmt::Display for UpgradeRefused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "the upgrade was refused: {}", self.status)?;
        match self.kind {
            Some(kind) => write!(f, ", because of actor kind {kind}"),
            None => Ok(()),
        }
    }
}
impl std::error::Error for UpgradeRefused {}

// Each owner below holds a live pointer from the matching C function until its `drop`, and the `Arc`s keep a parent
// alive for as long as its children. That is what the C API asks for, and it allows every handle on any thread.
struct HostOwner {
    raw: Raw,
    /// Made when the first asynchronous turn starts.
    queue: OnceLock<Option<Queue>>,
}
struct GuestOwner(Raw);
struct VmOwner {
    raw: Raw,
    host: Arc<HostOwner>,
}
struct ActorOwner {
    raw: Raw,
    vm: Arc<VmOwner>,
}
unsafe impl Send for HostOwner {}
unsafe impl Sync for HostOwner {}
unsafe impl Send for GuestOwner {}
unsafe impl Sync for GuestOwner {}
unsafe impl Send for VmOwner {}
unsafe impl Sync for VmOwner {}
unsafe impl Send for ActorOwner {}
unsafe impl Sync for ActorOwner {}

impl Drop for HostOwner {
    fn drop(&mut self) {
        unsafe { ffi::ores_vm_c_host_free(self.raw) } // ends every turn, and only then may the queue close
    }
}
impl Drop for GuestOwner {
    fn drop(&mut self) {
        unsafe { ffi::ores_vm_c_guest_free(self.0) }
    }
}
impl Drop for VmOwner {
    fn drop(&mut self) {
        unsafe { ffi::ores_vm_c_vm_free(self.raw) }
    }
}
impl Drop for ActorOwner {
    fn drop(&mut self) {
        unsafe { ffi::ores_vm_c_actor_free(self.raw) }
    }
}

/// The tenants of this process. Dropping it takes no more tenants. Open ones go on, and the core stops after the last.
pub struct TenantVmHost(Arc<HostOwner>);

impl TenantVmHost {
    /// `carriers` threads run guests, and `max_tenants` can be open at once.
    pub fn new(carriers: u32, max_tenants: u32) -> Result<Self, Error> {
        Self::with_core_scheduling(carriers, max_tenants, CoreScheduling::Off)
    }

    /// As [`Self::new`].
    pub fn with_core_scheduling(
        carriers: u32,
        max_tenants: u32,
        core_scheduling: CoreScheduling,
    ) -> Result<Self, Error> {
        Self::with_protection(carriers, max_tenants, core_scheduling, PredictorFlush::Off)
    }

    /// As [`Self::new`].
    pub fn with_protection(
        carriers: u32,
        max_tenants: u32,
        core_scheduling: CoreScheduling,
        predictor_flush: PredictorFlush,
    ) -> Result<Self, Error> {
        let version = unsafe { ffi::ores_vm_c_api_version() };
        if version < REQUIRED_API_VERSION {
            return Err(Error::CoreTooOld(version));
        }
        let options = ffi::HostOptions {
            carriers,
            max_vms: max_tenants,
            core_scheduling: core_scheduling as u32,
            predictor_flush: predictor_flush as u32,
            reserved: [0; 4],
        };
        let host = unsafe { ffi::atto_vm_c_host_new(&options) };
        if host.is_null() {
            return Err(Error::HostNotStarted);
        }
        Ok(Self(Arc::new(HostOwner {
            raw: host,
            queue: OnceLock::new(),
        })))
    }

    /// As it was when the host started.
    pub fn beside_guests(&self) -> BesideGuests {
        BesideGuests::from_code(unsafe { ffi::atto_vm_c_core_scheduling(self.0.raw) })
    }

    /// As it was when the host started. If a flush fails later, the process ends.
    pub fn predictors(&self) -> Predictors {
        Predictors::from_code(unsafe { ffi::atto_vm_c_predictor_flush(self.0.raw) })
    }

    /// Admits a lowered guest library by its SHA-256. Loading a library already runs its code, so an untrusted one is
    /// refused before the file is opened.
    pub fn load_guest(
        &self,
        path: &str,
        sha256: &str,
        trust: GuestTrust,
    ) -> Result<TenantGuest, Error> {
        if trust != GuestTrust::Reviewed {
            return Err(Error::UntrustedGuest);
        }
        let (Ok(path), Ok(sha256)) = (CString::new(path), CString::new(sha256)) else {
            return Err(Error::NotThatGuest);
        };
        let guest = unsafe { ffi::ores_vm_c_guest_load(path.as_ptr(), sha256.as_ptr()) };
        if guest.is_null() {
            return Err(Error::NotThatGuest);
        }
        Ok(TenantGuest(GuestOwner(guest)))
    }

    /// [`Self::open_limited`] with the default limits and this deadline for one turn.
    pub fn open(
        &self,
        tenant: &str,
        guest: &TenantGuest,
        turn_deadline: Duration,
    ) -> Result<TenantVm, Error> {
        // The core refuses a deadline of zero.
        let turn_deadline_ms = u32::try_from(turn_deadline.as_millis())
            .map_err(|_| Error::Refused(Status::InvalidArgument))?;
        let limits = TenantLimits {
            turn_deadline_ms,
            ..TenantLimits::default()
        };
        self.open_limited(tenant, guest, &limits)
    }

    /// `tenant` is up to 128 ASCII letters, digits, `.`, `_` and `-`.
    pub fn open_limited(
        &self,
        tenant: &str,
        guest: &TenantGuest,
        limits: &TenantLimits,
    ) -> Result<TenantVm, Error> {
        // C would cut the name at a NUL, and then two different tenants could end up with one name.
        let tenant = CString::new(tenant).map_err(|_| Error::Refused(Status::InvalidArgument))?;
        let mut status = 0;
        let raw = unsafe {
            ffi::atto_vm_c_open_guest_with(
                self.0.raw,
                tenant.as_ptr(),
                guest.0.0,
                &limits.into(),
                &mut status,
            )
        };
        if raw.is_null() {
            return Err(Error::Refused(Status::from_code(status)));
        }
        Ok(TenantVm(Arc::new(VmOwner {
            raw,
            host: self.0.clone(),
        })))
    }
}

/// A guest library that was admitted. Tenants opened from it keep it loaded.
pub struct TenantGuest(GuestOwner);

/// One tenant: its own memory, actors and limits. Dropping it kills the tenant if it still runs, without waiting.
pub struct TenantVm(Arc<VmOwner>);

impl TenantVm {
    /// `kind` is the index of the actor kind in the guest library.
    pub fn spawn(&self, kind: u32) -> Result<TenantActor, Error> {
        let mut status = 0;
        let raw = unsafe { ffi::ores_vm_c_spawn(self.0.host.raw, self.0.raw, kind, &mut status) };
        if raw.is_null() {
            return Err(Error::Refused(Status::from_code(status)));
        }
        Ok(TenantActor(ActorOwner {
            raw,
            vm: self.0.clone(),
        }))
    }

    /// Gives its actors the code of another guest. They keep their references, their waiting messages and the state of
    /// their last turn, and a later call with the earlier guest goes back.
    ///
    /// No turn of this tenant starts from now on, and this blocks up to `patience` for those that run. If that is not
    /// enough, the status is [`Status::Busy`]. Other tenants do not wait.
    ///
    /// If an actor's messages changed, its old code first handles what waits for it, up to the last message that `next`
    /// does not take. That is part of `patience` too. Meanwhile a call gets [`Status::InterfaceChanged`] for a message
    /// that `next` does not take, and [`Status::MailboxFull`] for one that only `next` takes. Afterwards those actors need
    /// the [`ActorTypes`] of `next`.
    pub fn upgrade(
        &self,
        next: &TenantGuest,
        patience: Duration,
    ) -> Result<Upgraded, UpgradeRefused> {
        let patience_ms = u32::try_from(patience.as_millis()).unwrap_or(u32::MAX);
        let mut result = ffi::UpgradeResult::default();
        let status = Status::from_code(unsafe {
            ffi::atto_vm_c_upgrade(
                self.0.host.raw,
                self.0.raw,
                next.0.0,
                patience_ms,
                &mut result,
            )
        });
        match status {
            Status::Ok => Ok(result.done),
            Status::InterfaceChanged | Status::StateChanged => Err(UpgradeRefused {
                status,
                kind: Some(result.kind),
            }),
            _ => Err(UpgradeRefused { status, kind: None }),
        }
    }

    /// What it has used so far. Still answers after the tenant has ended, and can wait for a moment while it ends.
    pub fn usage(&self) -> Result<TenantUsage, Error> {
        let mut usage = TenantUsage::default();
        let status = unsafe { ffi::ores_vm_c_usage(self.0.host.raw, self.0.raw, &mut usage) };
        match Status::from_code(status) {
            Status::Ok => Ok(usage),
            status => Err(Error::Refused(status)),
        }
    }

    /// Blocks until the tenant has nothing to do, or has ended: no turn runs, no message waits, and no request is open
    /// at a service. False if that takes longer than the timeout.
    pub fn wait_idle(&self, timeout: Duration) -> bool {
        let timeout = u32::try_from(timeout.as_millis()).unwrap_or(u32::MAX);
        let status = unsafe { ffi::ores_vm_c_wait_idle(self.0.host.raw, self.0.raw, timeout) };
        Status::from_code(status) == Status::Ok
    }

    /// Ends the tenant now, also in the middle of a turn. Does not wait.
    pub fn kill(&self) -> Status {
        Status::from_code(unsafe { ffi::ores_vm_c_kill(self.0.host.raw, self.0.raw) })
    }

    /// Lets the mail that is already queued run, then ends the tenant. Does not wait.
    pub fn begin_shutdown(&self) -> Status {
        Status::from_code(unsafe { ffi::ores_vm_c_begin_shutdown(self.0.host.raw, self.0.raw) })
    }

    /// Blocks until the tenant has ended, its memory is gone, and no thread can be inside it.
    pub fn wait_closed(&self) -> End {
        End::from_code(unsafe { ffi::ores_vm_c_wait_closed(self.0.host.raw, self.0.raw) })
    }
}
impl Drop for TenantVm {
    fn drop(&mut self) {
        self.kill(); // here and not in VmOwner, because an actor may keep that one
    }
}

/// An actor of one tenant. Dropping it only gives up this reference. The actor goes on until it stops or its tenant
/// ends.
pub struct TenantActor(ActorOwner);

impl TenantActor {
    /// Runs one turn and blocks until it ends. Returns the length of the reply. Both buffers are copied, so the guest
    /// never sees memory of this process.
    pub fn call(&self, input: &[u8], reply: &mut [u8]) -> Result<usize, CallError> {
        let Ok(input_length) = u32::try_from(input.len()) else {
            return Err(CallError {
                status: Status::PayloadTooLarge,
                needed: 0,
            });
        };
        let capacity = u32::try_from(reply.len()).unwrap_or(u32::MAX);
        let mut length = 0;
        let status = Status::from_code(unsafe {
            ffi::ores_vm_c_call(
                self.0.vm.host.raw,
                self.0.raw,
                input.as_ptr(),
                input_length,
                reply.as_mut_ptr(),
                capacity,
                &mut length,
            )
        });
        match status {
            Status::Ok => Ok(length as usize),
            status => Err(CallError {
                status,
                needed: length as usize,
            }),
        }
    }

    /// Starts one turn without holding a thread. The input is copied before this returns. The turn runs whether or not
    /// the future is polled or kept, and the future always completes, also if the tenant ends.
    pub fn start(&self, input: &[u8]) -> TenantTurn {
        let host = &self.0.vm.host;
        let refused = |status| TenantTurn::refused(CallError { status, needed: 0 });
        let Ok(input_length) = u32::try_from(input.len()) else {
            return refused(Status::PayloadTooLarge);
        };
        let Some(queue) = host.queue.get_or_init(Queue::new) else {
            return refused(Status::Busy);
        };
        queue.start(|raw, token| {
            Status::from_code(unsafe {
                ffi::ores_vm_c_start(
                    host.raw,
                    self.0.raw,
                    input.as_ptr(),
                    input_length,
                    raw,
                    token,
                )
            })
        })
    }

    /// Lets the mail that is already queued run, then ends the actor. Does not wait.
    pub fn stop(&self) -> Status {
        Status::from_code(unsafe { ffi::ores_vm_c_stop_actor(self.0.vm.host.raw, self.0.raw) })
    }
}
