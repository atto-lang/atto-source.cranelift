# Explicit worker supervisor fixture

Run the same checked Atto source through the native replay adapter for
each backend. Supply the adapter's usual compiler and runtime identity
environment variables, then run:

```sh
python3 -B tests/fixtures/worker-supervisor/replay.py python3 /path/to/replay-adapter.py
```

The launcher option `ATTO_REQUIRE_EXPLICIT_SUPERVISOR=1` requires explicit
selection during source checking and at authenticated native admission.
Omission or `0` retains the legacy root ownership behavior during
migration. The optional trusted host limit
`ATTO_WORKERS_MAX_CHILDREN` ranges from one to 128 (default 128); it counts
live children of the runtime-owned workers supervisor until physical DONE.
The pre-existing total bound of 128 actor slot admissions per source
root still applies.

This bounded profile supports request actors admitted in the root main,
and pipeline stages admitted by the root or a root-authorized task.
Pipeline stage mailbox capacity one is supported. Other request actor
mailbox options, guest-defined supervisors, hierarchy restart policies,
and source request-actor admission outside the root main require separate
implementation. The worker supervisor is a runtime-owned CONTROL lane;
no additional carrier thread is created.

The fixtures assert successful typed replies, quota release after STOP
and physical DONE, quota denial before a second live actor is admitted,
strict rejection at compile and launch, legacy compatibility when strict
mode is disabled, and static rejection of invalid, duplicate and
shadowed supervisor selections. The complete stdio actor pipeline is
also the real mixed V2 request and stage admission test.
