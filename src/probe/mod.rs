//! 探测层：主模块镜像、字符串/签名扫描、锚点收敛。

pub mod anchor;
pub mod image;
pub mod signature;

pub use anchor::{
    resolve_anchors, resolve_anchors_checked, Address, AnchorEvidence, AnchorOffsetBasis,
    AnchorSet, AnchorSpec, TrustedAddresses, DEFAULT_SPECS,
};
pub use image::{
    parse_pe, parse_pe_file, ModuleImage, PeInfo, PeSection, ProbeError,
};
pub use signature::{find_signature, find_string, find_string_in_ranges, Signature, SignatureError};
