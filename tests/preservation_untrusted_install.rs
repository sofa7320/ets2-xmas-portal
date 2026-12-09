//! 不可信锚点绝不触发 install：用计数桩证明 `hook::install` 调用次数为 0。
//!
//! 注入的锚点地址落在 `.rdata`（只读），经 `resolve_anchors_checked` 后应被整体
//! 置空，`portal_wiring_decision` 返回 fail-closed，`install_portal_hooks` 的计数桩
//! 因此一次都不会被调用；同时会产出一条 `reason=AnchorUnresolved`。
//!
//! _Requirements: 2.2, 2.8_

use ets2_xmas_portal::boot;
use ets2_xmas_portal::install_portal_hooks;
use ets2_xmas_portal::portal_wiring_decision;
use ets2_xmas_portal::probe::anchor::{
    resolve_anchors_checked, AnchorOffsetBasis, AnchorSpec, TrustedAddresses,
};
use ets2_xmas_portal::probe::image::{ModuleImage, PeInfo, PeSection};

fn rdata_info() -> PeInfo {
    PeInfo {
        is_64_bit: true,
        size_of_image: 0x8000,
        size_of_headers: 0x400,
        sections: vec![PeSection {
            name: ".rdata".to_string(),
            rva: 0x2000,
            virtual_size: 0x2000,
            raw_size: 0x2000,
            raw_ptr: 0x400,
            readable: true,
            executable: false,
            writable: false,
        }],
    }
}

#[test]
fn untrusted_anchor_makes_zero_install_calls_and_logs_anchor_unresolved() {
    let mut image = vec![0u8; 0x1000];
    let needle = b"portal_teleport";
    image[0x500..0x500 + needle.len()].copy_from_slice(needle);

    let info = rdata_info();
    let module = ModuleImage::from_pe(0, &info);
    let trusted = TrustedAddresses::new(0, info.sections.clone());
    let needle: &'static [u8] = b"portal_teleport";
    let needles: &'static [&'static [u8]] = Box::leak(vec![needle].into_boxed_slice());
    let specs: &'static [AnchorSpec] = Box::leak(
        vec![AnchorSpec {
            name: "portal_ui_lookup",
            needles,
        }]
        .into_boxed_slice(),
    );

    let anchors =
        resolve_anchors_checked(&image, &module, specs, 40, &trusted, AnchorOffsetBasis::FileOffset);

    // fail-closed：锚点被整体置空，且留下 AnchorUnresolved 记录。
    assert!(anchors.portal_ui_lookup.is_none(), ".rdata anchor must be dropped");
    assert!(anchors.untrusted.contains(&"portal_ui_lookup"));
    let details = anchors.unresolved_log_details();
    assert!(
        details.iter().any(|d| d.contains("reason=AnchorUnresolved")),
        "must log reason=AnchorUnresolved: {details:?}"
    );
    assert_eq!(
        details
            .iter()
            .filter(|d| d.contains("reason=AnchorUnresolved"))
            .count(),
        anchors.unresolved.len(),
        "exactly one AnchorUnresolved line per unresolved anchor"
    );

    // 计数桩：装配判定 fail-closed 后，install 调用次数必须为 0。
    let plan = boot::plan_for("1.62.3.3");
    let decision = portal_wiring_decision(&plan, &anchors);
    let mut install_calls = 0usize;
    let hooks = install_portal_hooks(&decision, |_name, _slot| {
        install_calls += 1;
        None
    });
    assert_eq!(install_calls, 0, "hook::install must be called 0 times for untrusted anchors");
    assert!(hooks.is_empty());
}
