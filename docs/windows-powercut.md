# Test an abrupt Windows VM shutdown

Use a disposable Windows 10 or 11 VM with the current repository and the
Rust toolchain. Use regular files inside the VM on persistent local storage.
The fixture never opens physical disk devices or requests a system shutdown.
Turn off the test VM from its hypervisor while leaving the host running.

Inside the guest, select one boundary and an unused output directory. The
directory must still exist after the VM reboots.

```powershell
$env:SIMULACRUM_POWERCUT_CASE = 'commit-torn'
$env:SIMULACRUM_POWERCUT_ROOT = 'C:\simulacrum-powercut-commit-torn'
$env:SIMULACRUM_POWERCUT_PHASE = 'prepare'
cargo test --locked --lib recovery::journal::powercut::vm_powercut_fixture -- --ignored --exact --nocapture
```

Wait for the guest to print `READY`. From the hypervisor, force off the guest
without a guest shutdown or saved state. Start the same guest and reconnect
to the same repository and test data. Restore the case and path environment
variables and run the verify phase:

```powershell
$env:SIMULACRUM_POWERCUT_CASE = 'commit-torn'
$env:SIMULACRUM_POWERCUT_ROOT = 'C:\simulacrum-powercut-commit-torn'
$env:SIMULACRUM_POWERCUT_PHASE = 'verify'
cargo test --locked --lib recovery::journal::powercut::vm_powercut_fixture -- --ignored --exact --nocapture
```

Use a fresh output directory for each case:

| Case | Prepared state when the guest is powered off |
| --- | --- |
| `initialize-output` | The new job's raw file is flushed in a staging folder and no job is published |
| `initialize-complete` | The empty job has been published and no read is armed |
| `read-armed` | The next read is registered in the durable journal |
| `payload-partial` | Half the payload is on disk and no checkpoint is committed |
| `payload-flushed` | The whole payload is flushed and no checkpoint is committed |
| `commit-torn` | The payload is flushed and the journal has a truncated commit record |
| `commit-complete` | The payload and its checkpoint are committed |

Verification checks that the earlier checkpoint is usable, that uncommitted
data remains missing even when bytes are present, and that the next pass
defers the interrupted range. It then explicitly retries the range and
checks that every output byte matches.

The automated Windows test kills and reopens a process at all seven boundaries. That
test does not simulate loss of the guest kernel or storage caches. Record the
guest Windows build, hypervisor, virtual storage cache settings, and outcome
for each forced power-off separately.

## Results

On 29 December 2026, all seven cases passed at commit `7d3fb36`. The host
built the debug library test executable with `cargo test --locked --offline
--lib --no-run`. The guest ran the executable with the test name and flags
above and the x64 MSVC runtime beside it. Each case used a fresh local
directory on the same persistent guest disk.

All runs used Windows 11 x64 build 26100.1742, VirtualBox 7.2.24 r175303,
an 80 GiB normal VDI on Intel AHCI SATA port 0 and host I/O caching disabled.
Guest cache settings were left unchanged. For each row, the host forced
the guest off after `READY`, restarted it and ran the verify phase.

| Boundary | Result | Reads after reboot (byte offsets) |
| --- | --- | --- |
| `initialize-output` | Pass | 0, 512, 1024 |
| `initialize-complete` | Pass | 0, 512, 1024 |
| `read-armed` | Pass | 1024, then 512 on explicit retry |
| `payload-partial` | Pass | 1024, then 512 on explicit retry |
| `payload-flushed` | Pass | 1024, then 512 on explicit retry |
| `commit-torn` | Pass | 1024, then 512 on explicit retry |
| `commit-complete` | Pass | 1024 only |

The [fixture](../src/recovery/journal/powercut.rs) verified all 1,536 bytes
in every case. In the four retry cases it first confirmed that bytes 512
through 1023 remained missing and suspect. These file-backed tests cover
guest power loss. Host power loss, physical drive failures and USB or SATA
disconnects require separate evidence.
