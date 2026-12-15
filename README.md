# Lapwind

Open source fan and lighting control for TongFang/Uniwill-based gaming laptops, as a free replacement for the manufacturer's control software.

> **Status: early development.** Nothing here is ready for everyday use yet.

## What it will do

- **Fan modes:** Quiet, Gaming and Turbo.
- **Your own fan curves**, following the CPU, the GPU, or whichever is hotter. Both fans run together by default, or can be set separately.
- **Target temperatures** in Gaming mode: the fans run as fast as needed to keep each chip at or below the temperature you set.
- **Keyboard RGB and light bar**, with lighting stored per fan mode.
- **Automatic profiles** for mains and battery, a keyboard shortcut to switch modes, and temperature and fan graphs.
- **Safety nets** that no setting can override: a minimum fan speed, full speed at 90 °C, and a return to the firmware's own fan control if anything goes wrong.

## Supported hardware

| Laptop | Status |
|---|---|
| TongFang GK7NXXR (controller project ID `0x10`), Ryzen 7 5800H + RTX 3060, per-key RGB keyboard `048D:6004` | Tested by the developer |
| Other TongFang/Uniwill laptops | Untested. Lapwind will only read sensors on unknown models until someone confirms they work |

Reports from owners of other models are welcome. Please open an issue with your laptop model and the output of the diagnostic command (to be added).

## Platforms

- **Windows 11:** first target.
- **Linux:** planned, for mainstream distributions such as Ubuntu, Debian, Fedora and Arch. Lighting and readings will work without kernel changes on recent kernels; fan control will need an optional kernel module until support reaches the mainline `uniwill-laptop` driver.

## Safety warning

Lapwind changes settings in your laptop's embedded controller, the chip that runs the fans. It is tested on one model only. Wrong fan settings can let your laptop run hot, and changing these settings may affect your warranty.

- Use it **at your own risk**. The software comes with no warranty (see the licences below).
- Do not run it at the same time as the manufacturer's control software: both would fight over the same settings. Lapwind stops the manufacturer's service while it controls the fans.
- If anything seems wrong, choose **Reset to firmware automatic**, or restart the laptop.

## How it was made

Lapwind is written from scratch. Its knowledge of the hardware comes from:

- the developer's own readings and tests on their laptop, and
- public facts (register addresses and protocols) from the open source Linux drivers [`uniwill-laptop`](https://docs.kernel.org/admin-guide/laptops/uniwill-laptop.html) (mainline Linux), [`tuxedo-drivers`](https://gitlab.com/tuxedocomputers/development/packages/tuxedo-drivers) and [`qc71_laptop`](https://github.com/pobrn/qc71_laptop).

No code from those drivers or from the manufacturer's software is included in this repository.

## Trademarks

TongFang, Uniwill, NVIDIA, GeForce, AMD and Ryzen are trademarks of their respective owners. They are used here only to describe which hardware Lapwind works with. **Lapwind is an independent project and is not affiliated with, endorsed by or supported by any of them.** Laptops built on these designs are sold under many brand names; those brands are not involved either.

## License

Lapwind is licensed under either of

- the Apache License, Version 2.0 ([LICENSE-APACHE](LICENSE-APACHE) or <https://www.apache.org/licenses/LICENSE-2.0>), or
- the MIT license ([LICENSE-MIT](LICENSE-MIT) or <https://opensource.org/licenses/MIT>),

at your option.

**Exception:** code for the Linux kernel, kept in the `kernel/` folder, is licensed under the GNU General Public License, version 2 or (at your option) any later version (`GPL-2.0-or-later`), as required for Linux kernel modules. That folder carries its own licence file.

### Contribution

Unless you explicitly state otherwise, any contribution intentionally submitted for inclusion in Lapwind by you, as defined in the Apache-2.0 license, shall be dual licensed as above, without any additional terms or conditions. Contributions to the `kernel/` folder are licensed under `GPL-2.0-or-later`.
