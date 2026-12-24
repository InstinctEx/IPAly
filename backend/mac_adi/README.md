# macOS CoreADI emulator

The four Python emulator modules are adapted from [os-findmy-e](https://github.com/sacca97/os-findmy-e/tree/d4d2a83/tools/machoadi), GPL-2.0-only. The upstream license is included. This subset runs a separately acquired Apple CoreADI library in a virtual CPU and virtual filesystem. It contains no Apple library, login scripts or credential storage. The integration pins the iTunes 12.8.3 build, uses operating-system cryptographic randomness and real time, removes environment-based runtime overrides and bounds emulation calls.

The virtual paths in `stubs.py` are synthetic macOS filesystem paths inside the emulator. They never refer to the host filesystem.
