# Galaxy S24 Ultra (SM-S928B) — native bootloader-unlock recon

Worktree branch `bl-unlock-recon`. Scope: how the stock One UI 9 (`S928BXXS6EZJ1`,
SPL 2026-10-05) boot chain encodes and enforces bootloader lock state, which
unlock/verify entry points the **public firmware** itself exposes without Samsung
engineering tools, what an unlock would actually buy OneiOS, and a decision matrix
of the not-supported-but-code-visible paths. Analysis only: no partition write, no
fuse write, no flashing; all phone contact was read-only `getprop`.

Evidence labels:

- **FACT** — asserted by a cited binary/symbol/string or a committed evidence file
  in the prior recon tree at `/home/akshay/Downloads/oem-unlock-re/` (referred to
  below as `OUR` = `.../oem-unlock-re/oems24-audit/`, `TOP` = `.../oem-unlock-re/`).
- **[U]** — unverified / inferred / extrapolated; stated as a guess.
- **LIVE** — read from the owner's phone over adb on 2026-12-03 (serial
  `R5CX315X6FT`, Android 17, `CP2A.260605.016.S928BXXS6EZJ1`), read-only.

Primary firmware artifacts (local, not in git): the EZJ1 ABL
(`~/Downloads/oem-unlock-re/oems24-audit/ablsrc-ou9-ezj1.elf`, outer FV
`abl-ou9-ezj1.fv.bin`, inner LinuxLoader `linuxloader-ou9-ezj1.pe`), the One UI 8.5
DZDP audit copies (`OUR/decompiled/linuxloader-oneui8.pe`, `odin-oneui8-dzg1.pe`,
`partitions/em.img`, `partitions/devinfo.img`), and One UI 7
(`OUR/decompiled/linuxloader-oneui7.pe`).

---

## 1. Who enforces lock state, and where ABL reads it

### 1.1 The layered picture (FACT unless noted)

| Layer | Component | What it enforces | State carrier |
|---|---|---|---|
| 0 | Qualcomm XBL secure boot (QFPROM root-of-trust fuses) | Authenticity of `abl`/`xbl`/TZ images themselves | QFPROM fuses, burnt in factory; **independent of Samsung "unlock"** — an unlocked Samsung bootloader still runs signed Samsung ABL only |
| 1 | Samsung ABL / LinuxLoader (AArch64 UEFI app inside `abl` FV) | AVB slot verification of boot/vendor_boot/dtbo/vbmeta; the orange/red "custom OS" state | `devinfo` partition, byte `+0x0d` = `IsUnlocked` |
| 2 | engmode QSEE trustlet (`em` partition → `/dev/block/sdd15`) + RPMB | **The only legitimate writer of `IsUnlocked=1`**: EM mode-bit 3 (`MODE_CUST_KERNEL`) | 256-bit mode bitmap held in RPMB (AES-256-GCM via `qsee_stor_*`/`qsee_kdf`), populated only by `INSTALL_TOKEN` of a Samsung-CA-signed token |
| 3 | Knox/TIMA warranty eFuse | Warranty bit (branded "Knox void"), tripped by unlock/custom-binary boot | QFPROM warranty fuse, read via TZ (`tima_get/set_warranty_vio_fuse`); surfaced as `ro.boot.warranty_bit` |
| 4 | Knox Guard (KG) fuses + kgstate | Commercial/MDA lock state machine (ENROLL→COMPLETE), prenormal lock | QFPROM KG fuses + `ro.boot.kg`/`knox.kg.state`; HLOS daemon KG state |
| 5 | HLOS (`OemLockService`, kgstate, KMX, SecSettings) | User/carrier *eligibility bookkeeping only* — never reaches ABL on One UI ≥ 8 | PDB OEM bit, `global.settings oem_unlock_allowed`, Knox props |

### 1.2 The precise unlock mechanism (ABL side)

- `devinfo` layout (4 KiB partition `devinfo`; `OUR/partitions/devinfo.img`,
  sha256 `ae8e0b01…f668220`): magic `"SAMANDR-BOOT!"` at `+0x0`, **`+0x0d` =
  `IsUnlocked` (uint8)**, `+0x0e` = `IsUnlockCritical`, `+0xc88` = `UnlockCount`.
  `+0x090` is an unrelated flag initialised to 1 (early hypotheses that `+0x90`
  was the lock bit were disproved — `OUR/notes/findings.md` claim #2, CONFIRMED).
- Writer matrix (`OUR/decompiled/root-to-boot-exploit-surface-analysis.txt` §3):
  in the audited DZDP LinuxLoader the **only non-round-trip writer of `+0x0d`
  is `SetUnlocked` (RVA 0x424cc)** — writes `+0x0d`, increments `+0xc88`
  (`UnlockCount`), persists the full 0xcd0-byte struct via helper 0xff30.
  Its only callers: the EM-sync dispatcher chain
  `BLInitToken → GetEMBit(3) → dispatcher 0x41f88 → 0x424cc` (entry 0x99a4) and
  the lock/unlock UI handler at 0xacd2c.
- Reader/consumers of `IsUnlocked` (RVA 0x41ed0): the libavb
  `read_is_device_unlocked` callback installed at `AvbOps+0x48` (0x51048/0x516c8),
  the AVB wrapper's unlocked branch logging
  **`"Device is unlocked, Skipping boot verification"`** (wrapper RVA 0x16358ff),
  and the lock/unlock UI flows (0x581dc, 0xacc70). All RVAs
  (`OUR/notes/findings.md` component note "ABL", CONFIRMED level).
- EZJ1 carry-over: `strings` of `TOP/linuxloader-ou9-ezj1.pe` still show
  `IsUnlocked`, `IsUnlockCritical`, `GetUnlockCount`, `Unable set the unlock value: %r`,
  `Device is unlocked, Skipping boot verification`, `For device unlock, Draw UnLock Img`,
  `[BLDP] unlock_count = %d`, `BL_EM_CMD_INIT/BL_EM_CMD_GET_MODES_BIT/GET_STATUS`,
  and `[OEM]LOCK:%d` — i.e. the One UI 8.x surface compiles unchanged into One UI 9.
  The One UI 7-only strings (`[OEM]Oem unlock value is %d`, `[FRP][OEM] init
  succeed!`, `[OEM]PLC:%x`) are **absent** in EZJ1, confirming Samsung's One UI 8
  decision survived into 9. **FACT** (string-presence level; the DZDP
  instruction-level audit stands in for EZJ1 — flagged **[U]** for exact EZJ1 RVAs).
- The unlock state is therefore **NOT** stored in UEFI variables: a full
  disassembly sweep of every `GetVariable` call in the DZDP LinuxLoader found no
  unlock-relevant variable consumer (`OUR/decompiled/abl-uefi-var-consumer-map.txt`,
  NEGATIVE RESULT). ABL stores boot state in the `devinfo` partition; RPM/ozpet/
  keymaster play no part in the decision (ozpet is not even referenced in the
  audited ABL — **[U]** statement of absence for EZJ1).
- The `OEMLOCK`, `FRPLOCK`, `_DEVICE_OEMFUSE_`, `dcd_oem_a`, `dcd_oem_b` strings
  exist in `TOP/abl-ou9-ezj1.fv.bin` (FACT, string-level). Their consumption sits
  in the Odin/download-mode module, not in the boot-decision path audited above;
  semantics **[U]**.

### 1.3 Where EM bit 3 comes from (the real gate)

`OUR/notes/findings.md` claims 6–14, 17–19 (CONFIRMED):

- The engmode TA (`em.img`, ELF64 AArch64 trustlet) implements command 21
  `GET_MODES_BIT` building a 256-bit bitmap (`mode>>6` word, `1<<(mode&0xff)` bit)
  from RPMB-held state (TA VAs: T3 dispatcher 0xf5083, GET_MODES_BIT 0xea8c,
  install 0xd830/2, token request 0x13940/11, ESS family 0x14cec/12).
- State is written only by `INSTALL_TOKEN` after the token passes:
  `ENG` magic, section parse (MODB/VALI/ISSU/DEVI/GRDB/INTE/ESUI/ISUI/GSUI/OPMODE),
  leaf-certificate validation against **four hardcoded 0x126-byte RSA-2048 SPKI
  trust anchors** pinned in the TA (subject CN must be `EngineeringMode`, or the
  whole-DER SHA-256 allowlist fallback at TA file 0xf4caa), and a PKCS#1 v1.5
  type-1 RSA-2048 signature whose recovered 32 bytes must equal SHA-256 of the
  signed body — which covers the **MODE section**, so mode 3 cannot be added to an
  existing token without re-signing. Did-binding: the token's DEVI record must
  equal the device's DID (memcmp 0xd0ac via binding check 0xcfcc), DID/class
  classifier at 0xe478 (retail DID ends `"11"`). Storage: RPMB, AES-256-GCM.
  A summary of every pin and length cap with addresses is in
  `OUR/decompiled/root-to-boot-exploit-surface-analysis.txt` §5–6.
- So: **the thing that encodes "unlocked" is a byte pair — `devinfo+0x0d` (mirror)
  and EM-bitmap bit 3 in RPMB (authority)**. No fuse encodes it; the Knox
  warranty/KG fuses encode consequences, not the state.

### 1.4 The fuse side-effects (warranty bit, KG, anti-rollback)

- Warranty eFuse: strings in `TOP/abl-ou9-ezj1.fv.bin` and
  `OUR/decompiled/odin-oneui8-dzg1.pe`: `tima_get_warranty_vio_fuse`,
  `tima_set_warranty_vio_fuse`, `Set Warranty Bit : %a`, `[WB] Set Warranty bit (%a)`,
  `[WB] KNOX warranty void`, `Didn't set Warranty Bit(TEST BIT) : %a`,
  `Already set the warrantybit`, `[BLDP] wb_fuse = 0x%x`. Tripped when the device
  boots with `IsUnlocked=1`/custom binary; **permanent** (OTP). Live state
  **LIVE**: `ro.boot.warranty_bit=0`, `ro.boot.flash.locked=1`,
  `ro.boot.vbmeta.device_state=locked`, `ro.boot.verifiedbootstate=green`,
  `ro.boot.veritymode=enforcing` (managed=yes), `knox.kg.state=Completed`,
  `ro.boot.kg=0x4`, `ro.boot.em.status=0x0`.
- Knox Guard fuses are a *separate* fuse family manipulated by the KG state
  machine (strings `[KG]Fail set fuse to COMPLETED/ENROLL`,
  `[KG] Succeed to set COMPLETE fuse`, `GetKGFuseFromBL/GetKGFuseFromTA`,
  `[BLDP] kg_fuse = 0x%x`, `[BLDP] kg_state = 0x%x`) — tripping them is a
  commercial-state event, not the unlock bit.
- Anti-rollback: `SW REV CHECK FAIL : [%a] Fused %d > Binary %d`, Odin dispatcher
  gate default-deny with per-image version offsets
  (`OUR/decompiled/odin-dispatcher-handler-audit.txt` §1; the device is at BL
  revision 6, Binary ≥ 6 required forever), and fuse mirroring via RPMB
  (`RPMBReadQfpromFuseStatus`, `QFPROM_CORR_ANTI_ROLLBACK_3 fuse value : 0x%08x`
  in `odin-oneui8-dzg1.pe`).

### 1.5 The HLOS side (kgstate, OemLockService, KMX)

- `framework.jar`/`services.jar`: `OemLockManager.isOemUnlockAllowedByCarrier()`
  forwards to Binder service `oem_lock` (`OemLockService`), which delegates to
  backend `VendorLockAidl` → `VendorLockHidl` → `PersistentDataBlockLock`
  (`OUR/decompiled/oem-lock-service-evidence.txt`, findings #20/#21). This chain
  feeds only the **Settings visibility** of the OEM-unlock toggle and the PDB
  mirror; the KMX audit proved KMX merely *reads* `sys.oem_unlock_allowed` for
  telemetry (findings #20). No write path from HLOS to ABL or the TA was found.
- LIVE (EZJ1): both `ro.oem_unlock_supported` and `sys.oem_unlock_allowed` are
  **absent from the property space** — Samsung has now retired even the HLOS
  plumbing that existed on DZDP (`ro.oem_unlock_supported=1` there). The AOSP
  `settings get global oem_unlock_allowed` still reads `1` (inert AOSP default).
  **FACT (live).**

---

## 2. Natively reachable unlock/verify entry points in the public firmware

Reachability refers to the owner's phone as it is (rooted, BL locked, KG Completed,
EZJ1). Gate types: "Knox 0x0 fuse" = nothing beyond KG/Warranty being clean; "hash
retail CAN satisfy" = the check terminates in locally computable state; "Samsung CA"
= requires Samsung's private key.

| # | Entry point | Code witness | Reachable on retail EZJ1? | Effective gate |
|---|---|---|---|---|
| a | Developer-options "OEM unlock" toggle → `OemLockService.setOemUnlockAllowedByUser` | `OUR/decompiled/oem-lock-service-evidence.txt`, `dex-callsites-*` | Toggle plumbing exists in services.jar; ABL-side consumer **stubbed to 0** | Carrier bool + KG prenormal (hash-free, retail-satisfiable) **but useless downstream** |
| b | ABL legacy OEM/FRP policy (`persistent` partition) | One UI 7: reads `persistent` at RVA 0xa0f70, can return 1 (`OUR/notes/findings.md` claim 4). One UI 8/9: function logs `[OEM]LOCK:%d` then `mov w0, wzr; ret` at 0xa141c; EZJ1 string `[OEM]LOCK:%d ` present | Dead on arrival — returns 0 unconditionally | none — it is a constant |
| c | Download-mode key-combo unlock confirm (Volume-Up flow, `"For device unlock, Draw UnLock Img"`, `device_unlock.jpg` in `imagefv`, `Pressed Volume Up!!`, `Move/Scroll : Volume Up/Down key`) | `TOP/abl-ou9-ezj1.fv.bin` strings; `OUR/decompiled/abl-post-unlock-auth-analysis.txt` §B (UI flow callers of IsUnlocked/SetUnlocked 0x581dc/0xacc70/0xacd2c) | **Prompt never appears**: it is offered only when the OEM allowance (b/a) evaluates non-zero; the audited builds return 0, and the audited device in download mode shows no unlock option (`TOP/UNLOCK-STATUS-PLAIN.md` §1) | chained to (a)/(b) — closed |
| d | Odin / download-mode flashing (USB, `LOKE` handshake) | `OUR/decompiled/odin-dispatcher-handler-audit.txt`, `odin-usb-*-audit.txt`; `SECURE DOWNLOAD : ENABLE` in the FV | Fully reachable (standard Odin), but every image is signature-, SWREV-, KG- and PIT-checked; `"Custom Binary(%a) Blocked By OEM Lock"`, `"All binaries are not allowed to be flashed due to KG locked"`, `"Failed to verify token"`/`"ODIN: USED token"`/`"Remaining token use count is zero"` for engineering binaries; `"EraseDownloadSignature"` and `"%a partiton is not allowed to download"` constrain what may land | Signatures from Samsung; the *legitimately-signed-image-flips-the-fuse* idea has **no evidence**: no handler in the audited ABL/Odin writes devinfo `+0x0d`, the EM bitmap, or any fuse as a function of flashing a valid image [U for EZJ1 instruction-level] |
| e | Engineering-Mode token path (AIDL `ISehEngmode` → `emservice` → TLC → TA): `makeTokenReq(modes=[3])` (txn 11) → Samsung backend signs → `installToken` (txn 2) → RPMB bit 3 → next boot `GetEMBit(3)` → `SetUnlocked(1)` | `OUR/notes/findings.md` claims 5, 7, 11–14, 18; `notes/engmode-hlos-tz-boundary-audit.md`; `notes/original-research.md` §6, 9 | Transport is reachable from root (`callerCheck` server-side is `mov w0,wzr; ret`; read-only txns 3/5/7/22 proven under SELinux Enforcing). **Cryptographic gate is Samsung's RSA-2048 CA** (CN `EngineeringMode`, SPKI-pinned) + DID + nonce + expiry binding | Retail CANNOT satisfy locally; requires Samsung's external signing authority |
| f | SatsService / `AT+ENGMODES` ESS channel (abstract socket → `em_ess_make_token_request` / `em_ess_install_token_v1`) | `OUR/decompiled/native-sats-ess-evidence.txt`, findings #15/#16 | Reachable in transport (service running, socket observed) | Same Samsung CA gate as (e), plus opaque 7-field ESS envelope semantics [U] |
| g | Direct `devinfo` write from root (patch `+0x0d=1`) | `OUR/decompiled/abl-devinfo-bypass-analysis.txt`: on the normal boot path ABL re-runs EM sync and **rewrites `+0x0d` back to 0**; only the `ERROR_ONLY` MemCardInfo-locate failure edge preserves a planted 1 into AVB | Writable today with root; **static**: chain is PARTIAL at best and PRESERVES state, never creates it; and even a live 1 gives AVB-orange state only, not a boot-authorisation change | Locally satisfiable — but inconsequential: *"AVB unlocked" ≠ "Samsung permits custom kernel"*; Samsung's second stage still demands EM bit 3 for that (`root-to-boot` Chain A, DEAD-END verdict) |
| h | OEMSBL/k-style raw RX packet paths → modern analogue is the Odin USB command set (`0x64/65/66` families) inside the ABL FV | `OUR/notes/sve-2026-3546-triage.md`, `odin-dispatcher-handler-audit.txt` §2 | Packets accepted; dispatcher default-denies undefined cmdids; per-command parse-before-verify audit **still open** (est. 3–5 d of static work) | No known lead; any "success" here would be an exploit, not a supported path |

Bottom line for §2: **every code-complete path funnels into one chokepoint —
EM bit 3 in the engmode TA — and the only key that reaches it is Samsung's.**
The consumer-visible flow (a+c) was amputated at the ABL side in One UI 8.0
(CZD1 already carries the full hardening, `OUR/notes/findings.md` CZD1 section)
and remains amputated in EZJ1.

---

## 3. THE METHOD, and what it would mean for OneiOS

### 3.1 The supported flow, precisely reconstructed (what it *would* be, and why it is closed)

On Samsung firmware where the flow still exists (e.g. this device class on
One UI ≤ 7-era *exposed* builds, or other models), the code path is:

1. HLOS: Settings → Developer options → **OEM unlocking** ON
   (`OemLockService.isOemUnlockAllowed()` aggregates carrier + device booleans;
   requires KG not prenormal — after a factory reset, up to ~7 days of network
   check-in before `knox.kg.state` settles to `Completed`; FRP must be
   reconciled; user toggle stored via `setOemUnlockAllowedByUser` → PDB bit +
   `CHANGE_OEM_UNLOCK_ALLOWED` broadcast).
2. Reboot to download mode; ABL/Odin front-end sees allowance != 0 and presents
   the Vol-Up unlock confirm (`For device unlock, Draw UnLock Img` /
   `device_unlock.jpg` assets ship in `imagefv` on EZJ1 — the machinery, minus
   the trigger).
3. Confirm → ABL sets unlock state through its `SetUnlocked`/devinfo path, the
   device factory-wipes userdata, and on next boot of a non-stock-verified
   binary the TIMA path burns the Knox warranty eFuse (`tima_set_warranty_vio_fuse`,
   `[WB] KNOX warranty void`) — permanent, `warranty_bit 0x0 → 0x1`.
4. Consequences: verified boot goes orange/red (`RoT: unlocked` state, AVB
   skipping boot verification per the `"Device is unlocked, Skipping boot
   verification"` branch), Knox-attested consumers (Samsung Wallet/Health/Secure
   Folder, Widevine L1 downgrades, some banking attestation) degrade, KG state
   machinery notices. RPMB stays provisioned; anti-rollback fuses stay.

On **EZJ1 specifically**, step 1's downstream consumer (b) is a stub returning 0
and step 2's prompt is consequently never shown (LIVE device confirmed, plus
string evidence above). Therefore:

**There is no supported, no-brick, retail-native unlock on this build. The only
code-complete route is the Engineering-Mode mode-3 token, whose issuance belongs
to Samsung.** Any other route found today would be an exploit against
XBL/ABL/Odin/TZ — the only publicly-known candidates (SVE-2026-3546 OOB in an
Exynos LK compressed-download path; CVE-2026-25302 non-ELF partition signature
checks) were triaged NOT-portable / NOT-verifiable to SM8650 S24
(`OUR/notes/sve-2026-3546-s24.md`, `OUR/oems24-audit/decompiled/cve-2026-25302-triage.txt`);
the live phone's SPL (2026-10-05) predates the SMR Nov-2026 fix wave, so at least
SVE-2026-3546's window is nominally open — with no demonstrated primitive [U].

Risk framing for the owner: any experiment in download mode touches the bit-board's
memory (XMIT buffers, erase-signature paths) and KG/fuse edges; nothing beyond
read-only probing is recommended without owner sign-off, per the mission rules.

### 3.2 Does OneiOS need the unlock? **No.**

- OneiOS's architecture is zero-flash: `xnuhost` runs as a **userspace Linux
  process on One UI's own kernel** (repo `README.md` "How it works"); nothing is
  booted by ABL, no boot/dtbo/vbmeta image is replaced, no custom kernel is
  loaded by the bootloader, and the iOS image is a plain directory + bind mounts
  under the rooted One UI session (KernelSU). AVB/dm-verity on the *stock*
  partitions stays green and enforcing (LIVE values above) — OneiOS never modifies
  them.
- What "unlocked" would concretely add for us, honestly:

| Would-be benefit | Actually needed by OneiOS today? |
|---|---|
| Persistently flash patched `boot`/`init_boot` (always-installed KernelSU instead of per-boot re-root) | Nice-to-have for convenience only; root already exists in the working session and everything OneiOS runs lives inside it [U on the exact persistence mechanism in use] |
| Disable dm-verity / custom `vbmeta` | Not needed: we don't modify system/vendor partitions; `veritymode=enforcing` coexists with OneiOS today (LIVE) |
| Boot an unsigned/custom kernel or DTBO from ABL | Not needed: we deliberately reuse One UI's kernel; no ABL involvement |
| Unsigned EL2 / own hypervisor | Irrelevant today: xnuhost is EL0/EL1 under Linux with Samsung's hyp staying at EL2. Unlock *could* someday allow a custom `hyp` image (abl-flashed), a major project with real brick surface — no current requirement |
| Odin-flash modified firmware (TVB, custom AB OTA) | Not needed; `phone stage`/side-load covers distribution without touching partitions |

So the honest statement: **KernelSU-rooted with a locked bootloader already
suffices for everything OneiOS does today; an unlock buys persistence of root and
headroom for future whole-firmware experiments, at the cost of a permanently
burned Knox/warranty fuse, degraded Knox/Widevine behaviour on the owner's daily
driver, and no measurable gain for iOS-in-userspace.** Recommended posture: stay
locked; revisit only if OneiOS ever needs to modify boot-partition content.

---

## 4. Decision matrix — not-supported-but-code-visible paths (informational only)

| Path (visible in code/data) | Where evidenced | What it really offers | Brick / trigger caveat | Verdict |
|---|---|---|---|---|
| engmode TA `sendFuseCmd` (AIDL txn 6, `ISehEngmode`) | `OUR/notes/original-research.md` §9 txn map; `engmode-hlos-tz-boundary-audit.md` shape map | Fuse command conduit from HLOS toward TZ **[U] exact semantics unknown** | Fuse burns are irreversible; untested transaction, unknown argument validation | Do not touch without Samsung-side knowledge; owner sign-off mandatory |
| engmode `INSTALL_TOKEN`/`TOKEN_REQUEST`/ESS family | findings #7–#16; TA command map | The *only* legitimate unlock primitive (mode 3) | Requires Samsung CA-signed token; install attempts consume/install state in RPMB (nonce/use-counters) — unwanted TA state mutation on a daily driver | Informational; pursue only if a token ever materialises |
| `AT+FRPUNLCK` / `AuthUnlockATCmd` + `libfrpunlock.so` (EM mode 60) | findings #17; `native-*-evidence.txt` | Clears Google FRP on `/dev/block/persistent` | Mutates FRP state; does **not** touch ABL lock (proven: zero effect on lock evaluation) | Usable in principle, irrelevant to unlock; do not run on the daily device |
| devinfo `+0x0d` plant (root write) | §2 row (g); `abl-devinfo-bypass-analysis.txt` | Only the ERROR_ONLY edge preserves it; AVB-orange cosmetic state; reverted on normal boots by EM sync | Writing a partition (out of mission scope); garbage devinfo forces ABL default-reset of the struct (safe-ish but blind write to a boot-critical partition) | Not a method; don't |
| Odin per-image signing exceptions (`"(Odin)This image doesn't check a signing..(%a)"`, 6 sites) | `odin-dispatcher-handler-audit.txt` §2 | Possibly non-security images exempt from signature check — enumerating the set is bounded static work (4–8 h) | None (analysis only) | Worth finishing if any Odinish work is ever resumed |
| Odin `0x66` compressed-download subcommands (SVE-2026-3546-style) | `notes/sve-2026-3546-s24.md` | On S24/SM8650 the decompressor that yields the Exynos primitive is absent (orphan strings) → exploit as-published does not port; transport facts (framing, commands) documented | Running PoCs fuses Secure-Boot KEY2 / flashes BL on the Exynos target — categorically forbidden on this phone | Closed unless a Qualcomm-side twin is found |
| CVE-2026-25302 (non-ELF partition signature, SM8650 listed) | `cve-2026-25302-triage.txt` | Existence confirmed, defect presence on S24 not shown; candidate code paths identified (LinuxLoader ELF verify strings; XBL `boot_elf_auth.c`) | Live SPL 2026-10-05 likely pre-fix [U]; exploiting a suspected boot-auth bug against the daily device = acceptable brick risk? No. | Park until a post-fix firmware diff exists |
| EDL / Sahara (PBL → signed firehose) | `~/Downloads/blscan/` (`xbl_s.melf`, `uefi.elf`, `apdp`, `devcfg`); apdp in Odin image list | EDL runs before Samsung ABL; e.g. apdp/modem provisioning, raw programming via Qualcomm programmer images | Loading any firehose requires a Qualcomm-registered signature; Samsung retail programmers handle only Samsung payloads; misuse bricks via wrong partition programming | Informational only; no unlock content visible in the local programmer artefacts [U] |
| KG fuse transitions (`[KG] … ENROLL/COMPLETE`, `GetKGFuseFromBL/TA`) | §1.4 strings | Knox Guard licence state machine, remotely driven | Burning KG fuses puts the device into KG states (potentially MDM-like locks) that are not consumer-restorable | Leave entirely alone |

---

## References (absolute paths of evidence sources)

- `~/Downloads/oem-unlock-re/UNLOCK-STATUS-PLAIN.md` — device/posture summary; download-mode prompt absence.
- `~/Downloads/oem-unlock-re/abl-ou9-ezj1.json`, `abl-ou9-ezj1.fv.bin`, `linuxloader-ou9-ezj1.pe` — One UI 9 (EZJ1) ABL; all EZJ1 string citations above were taken from these (mine, `strings` runs documented inline).
- `~/Downloads/oem-unlock-re/oems24-audit/notes/findings.md` — claims table (#1–#21) with confidence levels; CZD1/DZDP comparisons.
- `~/Downloads/oem-unlock-re/oems24-audit/notes/original-research.md` — chain description, TA command/txn maps, HLOS topology.
- `~/Downloads/oem-unlock-re/oems24-audit/notes/sve-2026-3546-s24.md` + `-triage.md` — Odin transport facts, non-portability verdict.
- `~/Downloads/oem-unlock-re/oems24-audit/notes/engmode-hlos-tz-boundary-audit.md` — AIDL shape map, TLC boundary.
- `~/Downloads/oem-unlock-re/oems24-audit/decompiled/`: `abl-post-unlock-auth-analysis.txt`, `abl-uefi-var-consumer-map.txt`, `abl-preavb-input-map.txt`, `abl-devinfo-bypass-analysis.txt`, `root-to-boot-exploit-surface-analysis.txt`, `odin-dispatcher-handler-audit.txt`, `oem-lock-service-evidence.txt`, `knoxnative-concrete-evidence.txt`, `cve-2026-25302-triage.txt`.
- Firmware archives: `~/Downloads/oneui9/fw/SM-S928B_5_20261013195631_uemhjh77fs_fac.zip` (+ extracted `bl/`), `~/Downloads/extracted/{bl-ou7,bl-ou8,hybrid}`, `~/Downloads/blscan/`.
- Live reads: adb `getprop` on serial `R5CX315X6FT`, 2026-12-03 (values quoted in §1.4–1.5).

*Guesses are marked [U]; everything else traces to the files above.*
