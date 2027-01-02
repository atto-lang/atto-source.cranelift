//! `TenantVmCApi.h`, version 12.
use crate::{TenantLimits, TenantUsage, Upgraded};
use std::ffi::{c_char, c_void};

pub type Raw = *mut c_void;

#[repr(C)]
pub struct HostOptions {
    pub carriers: u32,
    pub max_vms: u32,
    pub core_scheduling: u32,
    pub predictor_flush: u32,
    pub reserved: [u32; 4],
}

/// `AttoVmCOpenOptions`, which starts with an `OresVmCLimits`.
#[repr(C)]
#[derive(Default)]
pub struct OpenOptions {
    heap_bytes: u64,
    max_queued_bytes: u64,
    cpu_budget_ms: u64,
    max_actors: u32,
    mailbox_capacity: u32,
    max_inflight: u32,
    max_parallel_turns: u32,
    max_payload_bytes: u32,
    max_reply_bytes: u32,
    turn_deadline_ms: u32,
    restart_budget: u32,
    restart_window_ms: u32,
    restart_backoff_ms: u32,
    actor_stack_bytes: u32,
    reserved: [u32; 7],
}
impl From<&TenantLimits> for OpenOptions {
    fn from(limits: &TenantLimits) -> Self {
        Self {
            heap_bytes: limits.heap_bytes,
            max_queued_bytes: limits.max_queued_bytes,
            cpu_budget_ms: limits.cpu_budget_ms,
            max_actors: limits.max_actors,
            mailbox_capacity: limits.mailbox_capacity,
            max_inflight: limits.max_inflight,
            max_parallel_turns: limits.max_parallel_turns,
            max_payload_bytes: limits.max_payload_bytes,
            max_reply_bytes: limits.max_reply_bytes,
            turn_deadline_ms: limits.turn_deadline_ms,
            restart_budget: limits.restart_budget,
            restart_window_ms: limits.restart_window_ms,
            restart_backoff_ms: limits.restart_backoff_ms,
            actor_stack_bytes: limits.actor_stack_bytes,
            reserved: [0; 7],
        }
    }
}
impl From<OpenOptions> for TenantLimits {
    fn from(options: OpenOptions) -> Self {
        Self {
            heap_bytes: options.heap_bytes,
            max_queued_bytes: options.max_queued_bytes,
            cpu_budget_ms: options.cpu_budget_ms,
            max_actors: options.max_actors,
            mailbox_capacity: options.mailbox_capacity,
            max_inflight: options.max_inflight,
            max_parallel_turns: options.max_parallel_turns,
            max_payload_bytes: options.max_payload_bytes,
            max_reply_bytes: options.max_reply_bytes,
            turn_deadline_ms: options.turn_deadline_ms,
            restart_budget: options.restart_budget,
            restart_window_ms: options.restart_window_ms,
            restart_backoff_ms: options.restart_backoff_ms,
            actor_stack_bytes: options.actor_stack_bytes,
        }
    }
}

#[link(name = "tenantvm")]
unsafe extern "C" {
    pub fn ores_vm_c_api_version() -> u32;
    pub fn atto_vm_c_host_new(options: *const HostOptions) -> Raw;
    pub fn atto_vm_c_core_scheduling(host: Raw) -> i32;
    pub fn atto_vm_c_predictor_flush(host: Raw) -> i32;
    pub fn ores_vm_c_host_free(host: Raw);
    pub fn ores_vm_c_guest_load(path: *const c_char, sha256: *const c_char) -> Raw;
    pub fn ores_vm_c_guest_free(guest: Raw);
    pub fn atto_vm_c_default_open_options(options: *mut OpenOptions);
    pub fn atto_vm_c_open_guest_with(
        host: Raw,
        tenant: *const c_char,
        guest: Raw,
        options: *const OpenOptions,
        status: *mut i32,
    ) -> Raw;
    pub fn atto_vm_c_upgrade(
        host: Raw,
        vm: Raw,
        next: Raw,
        patience_ms: u32,
        result: *mut UpgradeResult,
    ) -> i32;
    pub fn ores_vm_c_usage(host: Raw, vm: Raw, usage: *mut TenantUsage) -> i32;
    pub fn ores_vm_c_vm_free(vm: Raw);
    pub fn ores_vm_c_spawn(host: Raw, vm: Raw, kind: u32, status: *mut i32) -> Raw;
    pub fn ores_vm_c_actor_free(actor: Raw);
    pub fn ores_vm_c_call(
        host: Raw,
        actor: Raw,
        input: *const u8,
        input_length: u32,
        output: *mut u8,
        output_capacity: u32,
        output_length: *mut u32,
    ) -> i32;
    pub fn ores_vm_c_stop_actor(host: Raw, actor: Raw) -> i32;
    pub fn ores_vm_c_begin_shutdown(host: Raw, vm: Raw) -> i32;
    pub fn ores_vm_c_kill(host: Raw, vm: Raw) -> i32;
    pub fn ores_vm_c_wait_closed(host: Raw, vm: Raw) -> i32;
    pub fn ores_vm_c_queue_new() -> Raw;
    pub fn ores_vm_c_queue_free(queue: Raw);
    pub fn ores_vm_c_queue_close(queue: Raw);
    pub fn ores_vm_c_start(
        host: Raw,
        actor: Raw,
        input: *const u8,
        input_length: u32,
        queue: Raw,
        token: u64,
    ) -> i32;
    pub fn ores_vm_c_queue_take(queue: Raw, ends: *mut TurnEnd, capacity: u32) -> u32;
    pub fn ores_vm_c_turn_end_free(end: *const TurnEnd);
    pub fn ores_vm_c_types_read(
        actors_json: *const u8,
        actors_json_length: u64,
        sha256: *const c_char,
        types: *mut Raw,
        output: *mut u8,
        output_capacity: u64,
        output_length: *mut u64,
    ) -> i32;
    pub fn ores_vm_c_types_free(types: Raw);
    pub fn ores_vm_c_to_frame(
        types: Raw,
        kind: u32,
        type_name: *const c_char,
        json: *const u8,
        json_length: u64,
        output: *mut u8,
        output_capacity: u64,
        output_length: *mut u64,
    ) -> i32;
    pub fn ores_vm_c_to_frame_with(
        types: Raw,
        kind: u32,
        type_name: *const c_char,
        json: *const u8,
        json_length: u64,
        actors: *const Raw,
        actor_count: u32,
        output: *mut u8,
        output_capacity: u64,
        output_length: *mut u64,
    ) -> i32;
    pub fn ores_vm_c_wait_idle(host: Raw, vm: Raw, timeout_ms: u32) -> i32;
    pub fn ores_vm_c_files_new(host: Raw, threads: u32) -> Raw;
    pub fn ores_vm_c_files_free(files: Raw);
    pub fn ores_vm_c_files_open(
        files: Raw,
        vm: Raw,
        kind: u32,
        types: Raw,
        grant: *const FileGrant,
        status: *mut i32,
        why: *mut c_char,
        why_capacity: u32,
    ) -> Raw;
    pub fn ores_vm_c_http_has_tls() -> i32;
    pub fn ores_vm_c_http_new(
        host: Raw,
        lookups: u32,
        ca_file: *const c_char,
        why: *mut c_char,
        why_capacity: u32,
    ) -> Raw;
    pub fn ores_vm_c_http_free(http: Raw);
    pub fn ores_vm_c_http_open(
        http: Raw,
        vm: Raw,
        kind: u32,
        types: Raw,
        grant: *const HttpGrant,
        status: *mut i32,
        why: *mut c_char,
        why_capacity: u32,
    ) -> Raw;
    pub fn atto_vm_c_deploy_new(
        host: Raw,
        options: *const DeployOptions,
        status: *mut i32,
        why: *mut c_char,
        why_capacity: u32,
    ) -> Raw;
    pub fn atto_vm_c_deploy_free(deploy: Raw);
    pub fn atto_vm_c_deploy_offer(
        deploy: Raw,
        name: *const c_char,
        built_in: Raw,
        why: *mut c_char,
        why_capacity: u32,
    ) -> i32;
    pub fn atto_vm_c_deploy_open_with(
        deploy: Raw,
        name: *const c_char,
        tenant: *const c_char,
        options: *const OpenOptions,
        status: *mut i32,
    ) -> Raw;
    pub fn atto_vm_c_deploy_poll(deploy: Raw, timeout_ms: u32) -> i32;
    pub fn atto_vm_c_deploy_started(deploy: Raw) -> i32;
    pub fn ores_vm_c_from_frame(
        types: Raw,
        kind: u32,
        frame: *const u8,
        frame_length: u64,
        output: *mut u8,
        output_capacity: u64,
        output_length: *mut u64,
    ) -> i32;
}

/// `OresVmCFileGrant`. A ceiling is an `OresVmCFileScopes`: allow_read, allow_write, deny_read and deny_write.
#[repr(C)]
pub struct FileGrant {
    pub root: *const c_char,
    pub ceilings: [[*const c_char; 4]; 6],
    pub max_written_bytes: u64,
}

/// `OresVmCHttpGrant`. A ceiling is an `OresVmCHttpScopes`: allow and deny.
#[repr(C)]
pub struct HttpGrant {
    pub ceilings: [[*const c_char; 2]; 6],
    pub max_open: u32,
    pub timeout_ms: u32,
    pub max_body_bytes: u64,
}

/// `AttoVmCDeployOptions`
#[repr(C)]
pub struct DeployOptions {
    pub socket: *const c_char,
    pub service: *const c_char,
    pub store: *const c_char,
    pub build: *const c_char,
}

/// `AttoVmCUpgrade`
#[repr(C)]
#[derive(Default)]
pub struct UpgradeResult {
    pub done: Upgraded,
    pub kind: u32,
    pub reserved: u32,
}
const _: () = assert!(size_of::<UpgradeResult>() == 32);

/// `OresVmCTurnEnd`
#[repr(C)]
pub struct TurnEnd {
    pub token: u64,
    pub reply: *const u8,
    pub reply_length: u32,
    pub status: i32,
    pub owner: Raw,
}
