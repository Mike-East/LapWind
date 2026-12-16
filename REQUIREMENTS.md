# Lapwind requirements

The maintainer's decisions, in one place. Each line says what was decided and when. Anyone
changing Lapwind's behaviour checks this list first. A change to any line needs the maintainer's
explicit agreement, asked as a question of its own: never folded into a question about something
else, and never inferred from feedback. When something here turns out wrong or impossible, say so
and ask; do not quietly work around it.

Status: **Done**, **Partly done**, **Not done** (with milestone), **Broken** (done once, since
lost), or **Open** (being decided).

## Product

| # | Requirement | Decided | Status |
|---|---|---|---|
| P1 | Replace the vendor's "TFG Gaming Center U" fan and lighting software, which is unreliable | 2026-12-14 | Partly done |
| P2 | Document how the vendor software talks to the hardware | 2026-12-14 | Done (HARDWARE.md) |
| P3 | Windows 11 version first, then Linux | 2026-12-14 | Windows partly done |
| P4 | Linux: mainstream distributions (Ubuntu, Debian as examples); not tied to Bazzite, which was a personal exploration | 2026-12-15 | Not done |
| P5 | Written in Rust | 2026-12-14 | Done |
| P6 | Name: Lapwind | 2026-12-15 | Done |
| P7 | Free and open source; licence MIT OR Apache-2.0 | 2026-12-15 | Done |
| P8 | Repository: github.com/Mike-East/LapWind | 2026-12-15 | Done |

## Fan modes

| # | Requirement | Decided | Status |
|---|---|---|---|
| F1 | Three modes: Quiet, Gaming, Turbo. Only three | 2026-12-15 | Done |
| F2 | **Turbo = both fans at 100%** (it replaced the design's "Full speed" mode), shown as the high mode light. No separate "Max fans" switch | 2026-12-15 | Done (owner confirmed on the laptop, 2026-12-16). Was broken in the first M4 feedback round (Turbo became the firmware's turbo preset and "Max fans" was added). Fixed 2026-12-15: "Max fans" removed; Turbo writes `0x50` (turbo and boost bits), which hardware test T-HW-08 showed gives both fans 100% within 2 s and the high mode light |
| F3 | Each mode matches the laptop's mode light: Quiet = low, Gaming = middle, Turbo = high | 2026-12-15 | Done: Turbo's `0x50` shows the high light (T-HW-08) |
| F4 | The laptop's mode button and the app stay in step, both ways, quickly | 2026-12-15 | Done (owner, 2026-12-16: "happy with the speed of transition now"). Quiet and Gaming switch fast both ways; switching into Turbo takes about a second, from the app and the button |
| F5 | Clicking a mode acts quickly (it took about 4 s) | 2026-12-15 | Done (under 1 s) |
| F6 | Quiet and Gaming: each can have its own fan curve based on CPU and GPU temperature, each chip separately or pinned together (example: 50% when either chip reaches 60 C), or stay on the firmware's automatic curve | 2026-12-14 | Done |
| F7 | Both fans run at the same speed by default, with the option to control them separately | 2026-12-14 | Done |
| F8 | Load curves into the firmware where possible, with safety nets | 2026-12-14 | Done |
| F9 | Gaming: target temperatures for CPU and GPU; the fans run at whatever speed keeps each chip at or below its target | 2026-12-15 | Done |

## Lighting

| # | Requirement | Decided | Status |
|---|---|---|---|
| L1 | Keyboard and light bar control, including the effects | 2026-12-14 | Done |
| L2 | One lighting for all modes is the default. "Different lighting for each mode" is an advanced option, off by default; when on, every mode has its own full lighting (turning it on starts each mode as a copy of the shared one). Replaces "lighting saved with each fan mode" (2026-12-14) | 2026-12-15 | Done (owner, 2026-12-16) |
| L3 | **No "leave unchanged" option** anywhere: every lighting setting is complete, and no mode silently shows another mode's lighting | 2026-12-15 | Done (owner, 2026-12-16) |
| L6 | Editing the lighting of a mode not in use previews it on the keys while the Lighting page shows that mode; leaving the page or picking the mode in use goes back | 2026-12-15 | Done, accepted by the owner 2026-12-16. Once or twice the preview seemed not to show, then worked when tried again; not confirmed. Revisit if it is seen again (R-APP-06) |
| L4 | Lighting changes apply quickly and the first time | 2026-12-15 | Partly done: much better; check in use |
| L5 | The keys show the colour picked in the app | 2026-12-15 | Partly done: "much closer" |

## App

| # | Requirement | Decided | Status |
|---|---|---|---|
| A1 | Look: its own, gaming style, as in the design (dashboard, curve editor, lighting, tray menu and mode pop-up, settings and safety). The app must match the design; compare side by side before handing over | 2026-12-15 | Partly done |
| A2 | Built with egui | 2026-12-15 | Done |
| A3 | Fonts: Inter and Chakra Petch, built in | 2026-12-15 | Done |
| A4 | No blank "ghost" buttons | 2026-12-15 | Done |
| A5 | The tray menu closes when you click elsewhere, as Windows menus do | 2026-12-15 | Done (owner, 2026-12-16: "working well now"). The menu takes focus when it opens; a click outside it closes it |
| A6 | A keyboard shortcut to change modes, configurable | 2026-12-14 | Done |
| A7 | Graphs of temperatures and fan speeds | 2026-12-14 | Done |
| A8 | Switch profiles automatically on battery or mains power | 2026-12-14 | Not done (M5) |

## How we work

| # | Requirement | Decided | Status |
|---|---|---|---|
| W1 | Keep the Rust toolchain clean; install nothing globally without agreement | 2026-12-15 | In CONTRIBUTING.md |
| W2 | No rebuild for each test; one release build per milestone | 2026-12-15 | In CONTRIBUTING.md |
| W3 | Test only what changed, at milestones; never rerun long tests on unchanged code | 2026-12-15 | In CONTRIBUTING.md |
| W4 | Every test guards a stated risk, with likelihood and impact recorded | 2026-12-15 | In CONTRIBUTING.md |
| W5 | Hardware tests, pushes and installing a service each need the maintainer's yes, every time | 2026-12-14 | Followed |
