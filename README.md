# WinNavi

Published by **Chillcoders LLC**. Author: **James Guan**. Windows utilities for hardware monitoring, diagnostics, privacy, and file recovery.

| Artifact | Role |
|----------|------|
| `winnavi-cli.exe` | **CLI** |
| `WinNavi.exe` | **GUI** |
| `WinNavi-*.msi` | **Installer** (desktop shortcut, optional startup + post-update) |

**Modularity:** core logic lives in the library (`telemetry`, `maintenance`). The CLI exposes commands; the GUI is a thin front-end over the same APIs (status, disable, enable, set, startup, post-update, integration). Prefer extending the library + CLI first; keep both binaries independently runnable.

```text
src/
  lib.rs / telemetry.rs / maintenance.rs / gui/mod.rs
  bin/cli.rs
  bin/gui.rs
wix/main.wxs                  MSI definition (cargo-wix)
.github/workflows/release.yml  Merge to main → semver bump → MSI → GitHub Release
```

---

## Install (end users)

1. Download the `.msi` from [GitHub Releases](https://github.com/jamesguan/WinNavi/releases).
2. Run the installer (Administrator).
3. On the feature page you can enable:
   - **Desktop shortcut** (on by default)
   - **Add to PATH** (on by default)
   - **Run when Windows starts** (off by default) — Startup-folder shortcut to the GUI
   - **Re-apply after Windows Update** (off by default) — scheduled task on WU Event ID 19 + logon backup that runs `winnavi-cli disable`

You can also toggle startup / post-update later in the GUI (**Automation**) or via CLI:

```powershell
winnavi-cli startup on
winnavi-cli post-update on
winnavi-cli integration
```

---

## FPS counter

Open **FPS counter**, pick a corner and select **Turn on**. Switch to the game and allow a couple of seconds for the first reading. You can minimize WinNavi to the tray. **Ctrl + Alt + F10** hides or shows the counter while enabled. **Turn off** stops capture and releases the shortcut. The corner is saved per user. Capture starts off on every launch.

The click-through counter follows the focused DirectX window, including non-game applications that use DirectX. Use windowed or borderless mode. Exclusive fullscreen, OpenGL, Vulkan and some hardware overlays may not work. If Windows denies access to frame events, run WinNavi as administrator.

The counter uses in-memory Windows ETW events from DXGI and Direct3D 9. It estimates the rate of successful Present calls on the busiest swap chain in a rolling one-second window. Display refresh, dropped frames and driver-generated frames can make the displayed frame rate different. The overlay does not inject code or write frame logs.

## File encryption

Open **Windows Tools → Encryption**. The tool works on one selected file at a time and leaves the original in place.

1. In **Encrypt**, choose the source, select **Save new key**, and pick a protected location for the private `.agekey` file. It is stored unencrypted. Keep it separate from the encrypted copy and back it up securely. Anyone with this key can decrypt the file. WinNavi keeps no backup.
2. After the saved key is read back and verified, select **Encrypt copy** and choose an unused output name. The file uses the [age library](https://docs.rs/age/0.13.0/age/) and a new hybrid post-quantum identity. The original remains readable.
3. In **Decrypt**, choose the binary `.age` file and matching WinNavi key. The full stream is authenticated before writing a new copy. Existing files are never replaced. The tool stages outputs in the destination folder, so choose a private folder with sufficient space. A crash can leave temporary files behind.
4. **Check file** recognizes selected headers and reports the Windows EFS flag. For WinNavi files, **Verify with key** authenticates the entire file. **Compare copy** also checks the length and exact matching prefix of a possible decrypted copy. A partial match cannot establish the cause. Other encryption formats require their own tools.

**BitLocker** uses the read-only [manage-bde status command](https://learn.microsoft.com/en-us/windows-server/administration/windows-commands/manage-bde-status) for mounted Windows volumes. **Find backups** lists possible PEM, AGEKEY, BEK and recovery text files by filename in a folder you choose, skipping reparse points. It does not display secret contents, reconstruct private keys or bypass encryption. Follow [Microsoft’s BitLocker recovery guidance](https://support.microsoft.com/en-us/windows/find-your-bitlocker-recovery-key-in-windows-6b71ad27-0b89-ea08-f143-056f5ab347d6) for account and organizational backups.

## Data recovery

Stop using the affected disk. If it contains the running OS, use another computer or boot from a different disk. Avoid installing WinNavi, downloading files or saving recovered copies on the affected disk. For failing hardware, use an existing sector image or a recovery specialist. See [Microsoft's recovery guidance](https://support.microsoft.com/en-us/windows/experience/backup-recovery/windows-file-recovery).

1. Open **Data recovery**. Choose **Open raw image** for a flat sector copy or **Find disks** for a physical disk. Check the model, size and disk number. Physical disk reads usually require administrator access.
2. After repartitioning or installing a new OS, choose **Deep scan**. It searches the whole source beyond current partition boundaries. **Lost partitions** focuses on NTFS metadata. **File signatures** searches contiguous data without using filenames. These modes never repair or write partition tables.
3. Leave the optional filter empty for a broad scan. On very large disks, enter a filename fragment or extension before scanning to prioritize matching results. Signature results have generated names, so use the extension (e.g. .zip for Office archives). Select **Start read-only scan**. Stop keeps partial results. Keep the application running and the source connected until export finishes.
4. Filter by candidate NTFS volume, name, extension or recovery method. **Deleted** means the NTFS record was marked unused. **NTFS** can include current files and files from a former volume. **Signature** indicates a possible file identified by its bytes. Candidates can be incomplete, overwritten or duplicated. Volume matches are estimates. Choose **All results** to see resident and signature files without volume matches.
5. Under **Recover to**, press **Choose recovery folder…**. In the Windows folder picker, select an existing folder on a different physical disk. Connect another drive and select **Refresh disks** if needed. Verify the displayed path and disk number, select results, then press **Save**. The scanner opens its source read-only. Save stays disabled until a destination is verified. The app checks Windows disk numbers again before every copy and rejects overlapping or unverifiable destinations, including other partitions on the same disk. For images, the protected source is the disk holding the image. Keep the original disk disconnected.
6. Output names include the source offset. Existing files are never replaced. Extensions outside the export allowlist, including SWF, gain a .recovered suffix. Verify the contents and scan them for malware before opening.

### Special locations

These modes search surviving NTFS records across the selected disk or image. They still read the full source, including former partitions.

- **Deleted from Recycle Bin** searches for records marked deleted, including files removed by emptying the bin. **Still in Recycle Bin** looks for records marked in use. These flags describe the recovered records and may reflect an older Windows installation.
- The scanner matches Recycle Bin data to original names when the corresponding metadata survives. Preview shows the recorded path if known. Results marked **Possible** have a matching filename pattern without confirmed metadata. The recorded path is never used as a save destination.
- **All deleted files** includes files deleted directly. **Desktop**, **Documents** and **Downloads** look for deleted files under folders with those names across user profiles, including matching original paths from the bin. Renamed folders or missing directory records may prevent matches.

If a location scan misses files, try **Deep scan** for file signatures. Signatures alone cannot establish that a file came from the Recycle Bin.

### Recovery progress

**Scan complete** means the results are ready for review. **Recovery complete** appears at 100% after all selected copies have been saved. The summary stays visible until you select **Back to results**. Use **Open folder** to inspect the destination. Stopped or incomplete runs show a separate summary and retain your selection.

While files are being saved, the upper bar tracks bytes copied across the selection. The lower bar tracks the current file. Transfer speed and estimated time remaining appear once enough data is available. A file counts as saved only after its writes finish and the destination is flushed. **Stop recovery** keeps completed copies and attempts to remove the unfinished copy. Failed files do not count toward completed bytes.

### Browse recovered folders

The folder tree shows candidate NTFS volumes and the folders that surviving records identify. Expand a branch with **+**, select its name to browse, or use **Up** and the clickable path above the list. **Include subfolders** controls both the file list and folder checkboxes. Folder counts reflect the current filters. A fraction shows how many matching files are checked.

Check a folder to select matching files in it. Selections persist across folders and searches. Use **Selected only** to review the full selection before saving. **Hide folders** gives the file list more space.

Missing ancestors are labeled **[Partial path]**. Files with no known parent appear under **Unknown location** or the Recycle Bin group. **Found by signature** groups unnamed results by extension. The tree is for browsing only. Saving still creates individual copies in the verified destination folder and never treats recovered paths as output directories.

### File types and previews

Use **File types to search for** before scanning or **Filter results** after scanning. Select any combination of Text, PDF, Adobe Flash, Videos, Images, Music & audio, and Other. **All types** clears the category filter. Results can only include categories searched in the original scan. The name field narrows the chosen categories further.

NTFS matches use filename extensions and additional media types registered in Windows. When names are missing, signature recovery covers selected contiguous formats including JPEG, PNG, BMP, WebP, PDF, ZIP, SWF, WAV, AVI, tagged MPEG-1 Layer III audio and common MP4-family containers. Select **Text** explicitly in Deep scan or File signatures to look for short sector-aligned, null-terminated UTF-8 fragments with spaces and line breaks. These are estimates and may contain unrelated text.

**Preview** reads into memory without creating a recovered copy. Depending on the format, it shows a text excerpt, image, first PDF page, video frame, audio sample of up to five seconds or SWF details. Press **Play short sample** to hear audio. Flash code never runs. Windows Media Foundation and available codecs determine media support. Files that are damaged, unsupported or need data beyond the 32 MiB preview limit may show only the file header.

Check individual files or choose **Select page** or **Select matches**. The selection persists when you change filters. **Selected only** shows the entire recovery selection. Review it before saving. **Clear selection** removes all checks.

Read-only access applies to the recovery tool's source handles. Windows and other programs may still write to a mounted disk. Use a hardware write blocker when preservation is critical. Avoid virtual disks, pooled storage and RAID configurations where Windows disk numbers can hide shared physical storage.

HDD scans use 8 MiB sequential blocks. SSD scans use 4 MiB blocks and skip parsing zero-filled blocks. Both still read the full source. The scanner retries failed reads in smaller blocks and stops after 64 MiB of unreadable data. It cannot restore overwritten or discarded bytes. No decryption, filesystem repair or directory-tree reconstruction is performed.

The NTFS reader checks record fixups, reads resident content and follows ordinary fragmented data runs when the record maps to a surviving primary or backup boot sector using a contiguous MFT layout. Sparse, compressed, encrypted and multi-record data streams are unsupported. The signature scanner assumes contiguous content and simple headers and trailers. Results are held in memory, limited to 100,000 signatures and 150,000 NTFS candidates including up to 75,000 marked in use. A narrower scan filter can help when records are omitted.

## Keyboard tester

Open **Windows Tools → Keyboard tester** or launch `WinNavi.exe --keyboard-test`. Press and release each key with the window focused. Check the held list for unintended keys and watch the last key’s press count for extra presses. The full-size US layout includes the number pad, stop, previous, play/pause, next, mute and both volume roller directions. Normal key repeat does not increment counts.

Windows shortcuts and media actions remain active. Events from all keyboards go to the same view. Some keys may be intercepted by Windows or keyboard software. Verify onboard K70 controls manually using their indicators or effects. The tester keeps per-key status in memory and clears it on Reset or when you leave the page.

## Hardware monitor

Open **Hardware → HDD / SSD → Space explorer**. Select a physical disk and click **Analyze** for its volume, or use **Choose folder**. The scan runs on demand and reads directory metadata only. You can stop it at any time.

**By folder** compares immediate subfolders and lists the total for files directly in the selected location. **Largest folders** includes nested folders, so totals overlap. **Largest files** ranks individual files throughout the tree. Each view shows up to 100 non-empty results. **Explore** scans a smaller subtree and **Back** restores the previous snapshot. Use **Rescan folder** to refresh it.

Percentages use the scanned logical byte total. Hard links count once per path. Compression, sparse files and skipped entries can make these figures differ from allocated disk space. The skipped count includes inaccessible entries, reparse points such as junctions, and offline items. Skipping a folder excludes its entire subtree.

Open **Hardware → AI** to track local workloads. Select **Rescan** before loading a model. Compare available GPU VRAM and physical RAM, CPU and GPU utilization, and each drive's read and write speeds and transfer totals. These counters include all applications and background activity. VRAM requires NVIDIA NVML. Each drive's two graphs share a scale based on its recent peak. Graphs keep 60 samples. Transfer totals cover the whole scan and reset when you rescan, resume, or reopen Hardware.

Open **Hardware** and switch the summary between **Usage**, **Temperatures** and **Disk space**. The CPU, GPU and HDD / SSD pages show up to 60 recent samples. Select a drive by number and letter. **Pause** stops sampling. **Resume** and **Rescan** start a fresh history. Rescan after changing drives or starting a sensor provider. Leaving Hardware stops sampling.

- CPU load uses Windows processor time. The Windows clock estimate may differ from instantaneous boost speeds. For package temperature, run LibreHardwareMonitor with its WMI sensor provider enabled, then rescan. Missing readings appear as unavailable.
- GPU readings use NVIDIA NVML from the installed display driver. Other GPU vendors are not supported.
- Disk activity is the percentage of time a disk is busy. Space used covers mounted fixed drive letters. Throughput uses decimal MB/s. Activity updates about once per second, volume space every five seconds and SMART data every ten seconds.
- Lifetime writes come from NVMe host data units or Samsung 870 EVO SMART attribute 241. Endurance is based on the manufacturer's [9100 PRO datasheet](https://download.semiconductor.samsung.com/resources/data-sheet/Samsung_NVMe_SSD_9100_PRO_Datasheet_Rev.2.0_10149814992944.pdf) and [870 EVO warranty](https://download.semiconductor.samsung.com/resources/warranty/Samsung_SSD_Limited_Warranty_English_US_10140201029126.pdf). Ratings are matched by model and capacity. The fraction of rated writes consumed is separate from SMART warnings and drive-reported wear. It cannot predict failure. No TBW rating is assumed for HDDs or unknown models.

## Windows Tools

### Hosts file

Select **Windows Tools → Hosts file** to scan `C:\Windows\System32\drivers\etc\hosts`. **Open in Notepad** opens the real file. Save any intended edits there, then click **Validate config** to compare mappings with the previous successful scan in this session. Closing the app clears that history. The scanner never edits the file or makes network requests.

The report checks IPv4 and IPv6 addresses, hostname syntax, duplicate entries, conflicting addresses, localhost redirection and overrides of selected update, login and payment domains. Review flags against your intended setup. The rules cannot establish who changed a file or detect every harmful mapping. Each section shows up to 50 findings. Scans are limited to 16 MiB and 250,000 mappings.

### Checksums

Open **Windows Tools → Checksums** in the GUI. Choose one file and paste the publisher's expected hash, then click **Verify**. The validator recognizes SHA256, SHA512, SHA384, SHA1 and MD5 by length. Use SHA256 for new lists.

For a batch, choose files, select an algorithm and click **Calculate**. **Save list** writes a new UTF-8 file on the same drive using relative paths. **Open list** accepts lines like `<hex digest> *filename` or `<hex digest>  filename`, up to 8 MiB and 10,000 entries. Check the paths before verifying. A match confirms integrity against the supplied digest, not whether a file is safe.

You can also drop files or a single .md5, .sha1, .sha256, .sha384 or .sha512 list onto the tab. Use the file pickers if Windows blocks drag and drop into the elevated app.

## NVIDIA application logging

Select **NVIDIA** in the sidebar or the compact page picker. This page refreshes every five seconds. Changes require Administrator rights. Windows bulk controls and post-update automation leave NVIDIA settings alone.

```powershell
winnavi-cli nvtopps       # Inspect plugin policy, log size and optional service startup modes
winnavi-cli nvtopps off   # Block plugin loading and restart NVIDIA Display Container LS
winnavi-cli nvtopps on    # Remove the override and restart the service
```

This unofficial workaround sets `DisableLoad` (DWORD) to `1` under
`HKLM\SYSTEM\CurrentControlSet\Services\NVDisplay.ContainerLocalSystem\Parameters\LocalSystem_nvtopps`.
Restore deletes only that value. The utility checks for the plugin before applying the block.
Changes force a service restart, which can interrupt NVIDIA features. Keep Display Container LS enabled.
Recheck after driver updates, which may reset the override.

**Verify disk writes** in Resource Monitor (`winnavi-cli open resource-monitor`). On the Disk tab, compare idle writes before and after for
`NVDisplay.Container.exe`, `nvcontainer.exe` and `FvContainer.System.exe`.
Inspect `C:\ProgramData\NVIDIA Corporation\nvtopps\nct\nvlog.nvlgstg`. Refresh shows a size snapshot.
An unchanged size alone cannot rule out overwrites. ON means loading is allowed.

**Optional services** show running state separately from startup mode. Disable stops the selected service and sets startup to Disabled. Record the original mode first. Set manual permits on-demand startup. Start automatically also starts the service immediately.
Telemetry Container can be absent even when the NVIDIA App telemetry plugin is installed. Disabling LocalSystem Container affects the whole host, including other NVIDIA App features. NetworkService Container can affect online features. FrameView supports performance monitoring.
In Installed apps, review NVIDIA App and FrameView SDK if unused. Keep the graphics driver and Control Panel,
PhysX for older games and HD Audio for HDMI or DisplayPort audio.

## How to build (developers)

Requires [Rust](https://rustup.rs/).

Use the PowerShell build scripts for distribution. They remap local source paths and check both executables for embedded Windows profile paths. A direct Cargo build can include your username in compiler-generated file paths.

```powershell
# Run from the repository root
.\build.ps1
```

Outputs:

```text
target\release\winnavi-cli.exe
target\release\WinNavi.exe
```

### Build the MSI installer (`cargo wix`)

WiX Toolset binaries are downloaded once into `tools\wix` (gitignored):

```powershell
.\build-msi.ps1
```

Or manually:

```powershell
# One-time: install cargo-wix + WiX binaries (see build-msi.ps1)
cargo install cargo-wix --locked
.\build.ps1
cargo wix --no-build --bin-path .\tools\wix
```

MSI output: `target\wix\`. `build-msi.ps1` uses `target-msi\` so a running GUI does not lock `target\release\*.exe`.

Installer options (feature tree):

| Feature | Default | Effect |
|---------|---------|--------|
| Desktop shortcut | On | Shortcut to GUI on Desktop |
| Add to PATH | On | `bin` on system PATH |
| Run when Windows starts | Off | Startup folder → GUI |
| Re-apply after Windows Update | Off | Task `TelemetryLoggingUtilityPostUpdate` |

**Post-update behavior:** listens for Microsoft Windows Update Client **Event ID 19** (successful install), waits 2 minutes, then runs `winnavi-cli disable --no-elevate`. A **logon** trigger is also registered as a backup when the event is missed (common after large feature updates).

---

## How to run

### GUI

Start on **Overview** for Windows telemetry status, cleanup history and quick links to checksums and the hosts file. Use **Telemetry** to review or change collection settings. **Cleanup** separates opening a location from clearing it. **System shortcuts** searches built-in tools by name or description. Appearance, automation and tray preferences are under **Settings**. Below 800 pixels wide the sidebar becomes a page picker.

```powershell
.\target\release\WinNavi.exe
# or after install:
# & "${env:ProgramFiles}\WinNavi\bin\WinNavi.exe"
```

### CLI

```powershell
.\target\release\winnavi-cli.exe status
.\target\release\winnavi-cli.exe disable
.\target\release\winnavi-cli.exe set diagtrack off
.\target\release\winnavi-cli.exe explain diagnostic-data
.\target\release\winnavi-cli.exe startup on
.\target\release\winnavi-cli.exe post-update on
.\target\release\winnavi-cli.exe integration

# Windows logs / tools (same buttons as GUI)
.\target\release\winnavi-cli.exe logs
.\target\release\winnavi-cli.exe open event-viewer
.\target\release\winnavi-cli.exe open privacy-feedback

# Clear logs (destructive; most need admin + --confirm)
.\target\release\winnavi-cli.exe clear-list
.\target\release\winnavi-cli.exe clear diagnosis --confirm
.\target\release\winnavi-cli.exe clear event-application --confirm
.\target\release\winnavi-cli.exe clear-all --confirm
```

---

## How to test

```powershell
.\build.ps1
.\target\release\winnavi-cli.exe status
.\target\release\winnavi-cli.exe set diagtrack off
.\target\release\winnavi-cli.exe status

# GUI: Verify status → change toggles → Verify status again
.\target\release\WinNavi.exe

# Installer locally
.\build-msi.ps1
# Run the MSI, confirm Desktop shortcut, optional features, then:
winnavi-cli status
winnavi-cli integration
schtasks /Query /TN TelemetryLoggingUtilityPostUpdate
```

---

## GitHub Releases (automatic)

Every **merge to `main`** runs `.github/workflows/release.yml`, which:

1. Bumps the semver in `Cargo.toml` from [Conventional Commits](https://www.conventionalcommits.org/) since the last `v*` tag  
   - `feat:` → **minor** · `fix:` / other → **patch** · `BREAKING CHANGE` / `!:` → **major**
2. Builds the MSI + `winnavi-cli.exe` / `WinNavi.exe`
3. Commits `chore(release): vX.Y.Z`, tags it, and publishes a GitHub Release

```powershell
# Typical flow
git checkout -b feat/my-change
# … commit with a conventional message, e.g. "feat: …" or "fix: …"
git push -u origin HEAD
# Open a PR → merge to main → release is created by CI
```

Manual bump (Actions → **Release** → **Run workflow**): choose `patch` / `minor` / `major` / `auto`.

First release after this setup: if `Cargo.toml` is ahead of the latest `v*` tag (e.g. bumped to **1.0.0** while `v0.3.0` exists), CI ships that version as a catch-up. Later merges bump from the new tag.

Repo: https://github.com/jamesguan/WinNavi

---

## Setting ids

| Id | What it controls |
|----|------------------|
| `diagnostic-data` | `AllowTelemetry` policy |
| `diagtrack` | Connected User Experiences service |
| `ceip-tasks` | CEIP / feedback scheduled tasks |
| `advertising-id` | Advertising ID |
| `tailored-experiences` | Tailored experiences |
| `ceip-policy` | SQM / CEIP policy |
| `app-inventory` | AppCompat AIT / inventory |

---

## Notes

- **WinNavi 1.14** succeeds TLUW. The installer upgrades the previous product. Preferences, cleanup history, and task identifiers retain their original internal names for compatibility. Update scripts to call `winnavi-cli.exe` and launch the app with `WinNavi.exe`.
- Does not disable Windows Update or Defender.
- Post-update re-apply cannot catch every Microsoft reset; the logon backup helps after feature updates.
- Windows Home may ignore some policy keys.
- Reboot after a full lockdown is recommended.
- **Overview** shows allowed and blocked settings and a breakdown of log and temporary file cleanup. Hover over a bar for daily totals (`winnavi-cli history`).
- Optional **system tray** (Automation): close hides to tray; right-click for Open / Disable telemetry / Clear safe logs / Quit.

## Disclaimer / liability

**USE AT YOUR OWN RISK.** This software is provided **AS IS** with **NO WARRANTY**. The authors accept **NO LIABILITY** for data loss, system damage, compliance issues, or any other claim arising from its use.

Full waiver (also shown on first GUI launch): [DISCLAIMER.md](DISCLAIMER.md). CLI: `winnavi-cli disclaimer`.

This is not legal advice; consult an attorney if you need formal protection.

## License

[PolyForm Noncommercial License 1.0.0](https://polyformproject.org/licenses/noncommercial/1.0.0) — see [LICENSE](LICENSE). The license’s **No Liability** section applies; [DISCLAIMER.md](DISCLAIMER.md) adds product-specific risk and indemnity language.

**Personal / private and other non-commercial use only.** Commercial use is not allowed.  
(This is source-available, not OSI “Open Source,” which requires allowing commercial use.)
