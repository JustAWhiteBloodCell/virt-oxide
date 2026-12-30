//! View models, smart defaults and change planning for virt-oxide.
//! No GUI dependency: everything here is tested with plain `cargo test`.

pub mod connection;
pub mod console;
pub mod default_network;
pub mod firmware;
pub mod gl_probe;
pub mod gpu;
pub mod host;
pub mod host_3d;
pub mod hotkeys;
pub mod instance;
pub mod library;
pub mod memory;
pub mod menu;
pub mod networks;
pub mod new_vm;
pub mod nic;
pub mod osinfo;
pub mod ova;
pub mod ovf;
pub mod palette;
pub mod path_access;
pub mod prefs;
pub mod saved_vm;
pub mod scaling;
pub mod snapshots;
pub mod storage;
pub mod summary;
pub mod tabs;
pub mod terminal;
pub mod tray;
pub mod usage;
pub mod vm_ops;
pub mod vmx;
pub mod xml_history;
