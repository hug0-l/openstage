# 01 — Methodology, evidence map and clean-room protocol

## 1. Observation techniques actually used

All work was static/offline on the three delivered inputs. Nothing was installed
system-wide, no network service was contacted, no licence/activation endpoint was queried.

| Technique | Tooling | Applied to | Output used |
|---|---|---|---|
| Container identification | 7-Zip 26.04 (`7z l -slt`, `7z x`) | Wirecast bootstrapper | NSIS-2 (Deflate) wrapper, 44 payload files, 485,710,009 bytes expanded |
| PE inspection | Python `pefile`, PowerShell `Get-AuthenticodeSignature`, version resources | EXE/DLL | machine, linker/timestamp, version strings, signer |
| MSI dump | `msiexec /a … /qn TARGETDIR=…` + `WindowsInstaller.Installer` COM (`OpenView`, `ColumnInfo(0)`, `StringData`/`IntegerData`) | `Wirecast.msi` (extracted from NSIS), `Switch-6.0.msi` | all tables exported to TSV: Property, Feature, File, Component, Directory, Registry, Shortcut, CustomAction, LaunchCondition, Upgrade, WixFirewallException, sequences, … |
| Resource extraction | Python XML parsers | Wirecast `rsrc\scriptdocs\*.html`, `rsrc\scriptingexamples`, `rsrc\*.xml`, `eva_plugins\…\*_description.xml`, `rsrc\startup_media\tutorial.wcst`; Switch `xml\*.xml`, `localization\en.xml` | API reference, UI command model, key bindings, preference fields, plugin descriptor schema, document schema |
| String sweeps | own ASCII+UTF-16LE scanner over PE files | `Switch.exe`, `Wirecast.exe`, `wirecastd.exe`, `SupportAssistant.exe` | CLI switches, URL schemes, engine command vocabulary, error/status strings |
| Documentation extraction | `pypdf` text extraction of the five shipped PDFs | Capture package | 212-page Admin Guide, 188-page User Guide, release notes, release matrix, update guide (≈600 k chars) |
| MIB parsing | regex over SMIv2 text | `SNMP\Telestream-Mib.mib`, `SNMP\Telestream-Live-Mib.mib` | `evidence/capture-snmp-mib-objects.tsv` |

Working artefacts (re-creatable from the inputs; kept in
`%TEMP%\opencode\re\`): `wirecast\boot\` (NSIS payload), `wirecast\admin\`
(2,207 files, 1,129,100,125 bytes), `switch\admin\` (205 files, 432,574,162 bytes),
`switch\msitables\`, `wirecast\msitables\`, `capture\docs\*.txt`, `strings\*.txt`,
`analysis\` summaries, helper scripts (`dump_msi.ps1`, `strings_scan.py`,
`wirecast_apidocs.py`, `switch_xml_summary.py`, `docfind.py`, `make_evidence.py`).

No decompiler output, disassembly listing or copied source is part of the deliverables.
Everything here was derived from tables, names, descriptor/XML schemas, file formats,
resource strings, shipped documentation, MIB text and prose written from those facts.

## 2. Input fingerprints and packaging chain (summary)

### Wirecast 16.5.6
- `wirecast-16-5-6.exe`: x86 GUI PE stub (linker 6.0, timestamp 2008-10-11 05:49:01) wrapping
  an **NSIS-2** archive (Deflate, non-solid). Valid Authenticode signer `CN="Telestream, LLC."`.
- NSIS payload root: `Wirecast.msi` (449,576,960 B; SHA-256
  `B31CA8F7E162E84D8D7D9E8058E8CACB5B04C984E00E7A834720A551997A94BC`),
  `VC_redist.x64.exe`, `MicrosoftEdgeWebview2Setup.exe`, `InstallerUI.exe`, `core.dll`,
  `keel.dll`, `clint.dll`, `eva.dll`, `DesktopAnimation.dll`, `WebView2Loader.dll`,
  `eula.rtf`, `eva_plugins\widgets.dll`, and `rsrc\` (InstallerUI.xml, colors/fonts/icons/
  styles/resources.xml, `patois_common_<12 langs>.xml`, checkbox PNGs, loading frames,
  logo/button SVGs).
- MSI: InstallShield-style (VSD* properties). ProductName **Wirecast**, ProductVersion
  **16.5.6.461**, Manufacturer **Telestream LLC**, ProductCode
  `{C7C7CD33-CFCF-4CDC-930E-A9CBDB843FB2}`, UpgradeCode
  `{0364A040-541F-4C42-A678-311777B4BBC3}`, ALLUSERS=1, ProductLanguage=0, single feature
  `CompleteInstall` ("All Files"), 2,209 File rows, 2,228 components.
- Default target: `[ProgramFiles64Folder]\Telestream\[ProductName]` →
  `C:\Program Files\Telestream\Wirecast`.
- `Wirecast.exe`: x64, FileVersion `16.5.6.461`, ProductVersion `16.5.6.461 (892f0a5c)`,
  CompanyName `Telestream LLC`.
- `wirecastd.exe`: x64, 389,784 B, no version resource; token `-deadmantimer` observed;
  firewall exception name "Wirecast Daemon (Install)".

### Switch 6.0
- `Switch-6.0.msi`: OLE compound file (WiX v3-style MSI), valid Authenticode signer
  `CN="Telestream, LLC."`. ProductName **Switch 6.0**, ProductVersion **6.0.0.3930**,
  Manufacturer **Telestream**, ProductCode `{91AC542F-6367-447B-A5AD-D1711E7090F1}`,
  UpgradeCode `{F7CB88DC-A94E-4AF3-8CD0-8781FD06678F}`, ProductLanguage 1033, ALLUSERS 1,
  ARPNOMODIFY 1, features `DefaultFeature` + `VCRedist`, 204 File rows (205 files extracted,
  432,574,162 bytes), WixUI InstallDir UI.
- INSTALLDIR = `[ProgramFiles64Folder]Telestream\Switch 6.0`.
- `Switch.exe`: x64, FileVersion `6.0.0.3930`, FileDescription `Switch 6.0`, 15,143,424 B.
- Embedded VC90 CRT x64 SxS payload, Start Menu + Desktop shortcuts (`Switch`).

### Lightspeed Live Capture 4.0.1 package (`Capture_v4.01\`)
- Delivery tree: `Documentation\` (5 PDFs), `Installers\` (Telestream + vendor installers),
  `SNMP\` (README.txt + 2 MIBs), `Wallpaper\` (2 JPGs).
- Key artefacts: `Installers\Live Capture Installer\Telestream_Live_Capture_4.0.1.533_Setup.exe`
  (846,168,672 B; SHA-256 `61ab759c1d55b2de68f7d441afafc533ab855da88c72816b02040c34f0aa76f8` from
  vendor `*_scan_summary.log`, ClamAV clean), `Vantage_8.2.817_Web_Applications_Setup.exe`
  (207,473,200 B; SHA-256 `dcc86df1d62c873ada01abbe8905d26e8c0320b60e303afc6dabd0a4f67f3373`),
  `Vantage_8.2.77\Vantage_8.2.77_Setup.exe`, `Vantage_8.2.77_Client_Applications.msi`,
  `8.2_UP3\Vantage_8_2_UP3_Setup_8.2.296.0.exe`, 13 `.nupkg` ComponentPacs (base +
  `ComponentPacs_Updates`), AJA 17.5 drivers/firmware, NVIDIA 573.73, Mellanox WinOF2
  25.4.50020 + Rivermax 1.70.32, LSA RAID ZIP, USB-serial/USB-422 utilities, ipmitool.
- Release identity (Documented): v4.0.1, 2026-05-31. Vantage Core/UP3 8.2.77 / 8.2 UP3;
  Live Source Manager 4.0.1.1436; Web Apps 8.2.817; Capture ComponentPac 2026.2.0.533;
  AJA driver/firmware 17.5; Rivermax 1.70.32; MLNX WinOF2 25.4.50020; GPU 573.73;
  VROC 9.0.0.2063.

## 3. Clean-room protocol (normative for this project)

1. **Two-team separation.** Only the spec team touches the three inputs and anything derived
   from them. Implementers receive this folder and nothing else. Build logs/crash dumps/sample
   media from the spec team's machines containing original binaries are not shared.
2. **No copying.** Icons, images, audio, fonts, templates, virtual sets, LUTs, preset XML,
   localisation XML, help web pages, PDFs, EULA text and third-party DLLs from the payloads are
   reference-only. The reimplementation uses original or properly licensed assets. Compatibility
   identifiers at API/CLI/file boundaries (registry key names, ProgIDs, CLI flags, URL scheme
   names, extensions, command names, SNMP object names) are facts, not creative expression.
3. **Question loop.** An implementer who needs behaviour not stated here raises a written
   question (`WC-Q-nn` / `SW-Q-nn` / `LC-Q-nn`). The spec team may run new read-only experiments
   on the original and answers in writing; answers are appended to the relevant spec.
4. **Independent implementation of standards.** Where the original embeds third-party
   libraries (MainConcept, x264, NDI, CEF, VLC, Zoom SDK, AJA, Rivermax, Whisper, etc.) the
   spec states required observable behaviour and format; the implementation chooses lawful
   components. Features depending on licensed codecs/SDKs are called out as substitutable.
5. **Licensing/anti-circumvention boundary.** No requirement asks for bypassing licence checks,
   forging serials or reproducing Telestream's activation protocol. Requirements describe only
   user-visible licence states and resulting feature limits so the reimplementation can model
   its own licensing equivalently.
6. **Jurisdiction.** Interoperability/reverse-engineering rules vary by jurisdiction; have
   counsel confirm the intended use and distribution before shipping anything derived from this
   specification.

## 4. Known caveats / traps found while observing

- The Wirecast scripting HTML (`rsrc\scriptdocs`) is old (header shows empty `Version`). Its
  navigation lists `AssetCount` and `AssetByIndex` pages that are **absent** from disk (48 pages
  exist). Treat the API as documented; verify any missing member live before making it normative.
- Wirecast scriptdocs mention menu paths from an older UI ("Switch --> Transition Speed",
  "Layout --> …"); current UI labels differ. Behaviour, not menu caption, is normative.
- WiX/NSIS UI property names and installer error strings are trivia; only automation-relevant
  properties, upgrade codes and actions are kept.
- Capture MIB: the header comment block says `.Telestream(10910)…`, but the normative
  `MODULE-IDENTITY ::= { enterprises 47445 }` is used by both MIBs. Also `README.txt` says
  "one SNMP Notification (Alert): Loss of Signal Event" whereas the MIB defines three
  notifications. The spec follows the ASN.1 MIB (normative); README is stale.
- Windows PowerShell 5.1 redirection produces UTF-16 files; `evidence/*.tsv` are UTF-8 with headers.
- Strings extracted from large binaries contain upstream library paths, OAuth/billing host
  names and obfuscated blobs. They are recorded only where they define an interface; secrets or
  keys seen in strings are deliberately not reproduced.

## 5. Priority gaps (questions for the spec team before coding the area)

| ID | Area | Unknown |
|---|---|---|
| WC-Q-01 | Local WebSocket | `http://127.0.0.1:7272` listener in Wirecast: protocol, peers, auth. |
| WC-Q-02 | HTTP stats | Exact JSON schema of `/api/v1/stats.json` and `legend.json`. |
| WC-Q-03 | Scriptdocs gaps | `AssetCount` / `AssetByIndex` semantics (nav lists, files missing). |
| WC-Q-04 | Document format | Full `.wcst` schema beyond observed `document/assets/shots/event/veil_graphic`; `.wcstset` schema; `.wcstrec` role. |
| WC-Q-05 | Settings | On-disk preference store for Wirecast (registry vs `%APPDATA%` files) — not observed in MSI. |
| SW-Q-01 | Engine grammar | Exact request/response JSON envelopes and parameter grammar for the Switch Engine WebSocket command set. |
| SW-Q-02 | Settings store | Where Switch persists preferences/licence cache (not in MSI registry rows). |
| SW-Q-03 | URL task XML | Schema of XML tasks produced by `ConvertCommandLineToXmlTasks` / `ConvertURLEventToXMLTask`. |
| LC-Q-01 | REST schemas | Live Source / Live Capture API request/response bodies (vendor exposes only `/help/index.html` after workflow creation). |
| LC-Q-02 | ComponentPac internals | Internal structure of `.nupkg` payloads and installer service registrations. |
| LC-Q-03 | SNMP bindings | Transport config (UDP 161/162 defaults, community strings) — not in MIB/README. |
