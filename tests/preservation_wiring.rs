//! 保持性用例：修复不得改变非缺陷路径的可观察行为。
//!
//! 覆盖（本轮只针对**传送**能力；货物能力已分离到 `ets2_xmas_cargo`）：
//! * 未知版本（非 Tier1）下装配序列不装能力、不写内存；
//! * 未装插件（未初始化）时无副作用——装配判定在空锚点上恒 fail-closed；
//! * 不可信锚点（落在 .rdata）永不可装。
//!
//! 这些判定是 `init_impl` 实际调用的纯函数，因此用例与生产同源。

use ets2_xmas_portal::boot;
use ets2_xmas_portal::install_portal_hooks;
use ets2_xmas_portal::portal_wiring_decision;
use ets2_xmas_portal::probe::anchor::{
    resolve_anchors_checked, Address, AnchorOffsetBasis, AnchorSet, TrustedAddresses,
};
use ets2_xmas_portal::probe::image::ModuleImage;

fn anchor_set(ui: Option<u64>, activate: Option<u64>) -> AnchorSet {
    AnchorSet {
        portal_ui_lookup: ui.map(Address),
        portal_activate: activate.map(Address),
        cargo_market_slot: None,
        evidence: vec![],
        unresolved: vec![],
        untrusted: vec![],
    }
}

#[test]
fn unknown_version_installs_nothing_and_writes_no_memory() {
    // 1.63.0.0 → Unsupported：即便锚点看起来齐全，也不许装。
    let plan = boot::plan_for("1.63.0.0");
    assert!(!plan.portal_enabled() && !plan.cargo_enabled());

    let decision = portal_wiring_decision(&plan, &anchor_set(Some(0x1000), Some(0x2000)));
    let mut calls = 0usize;
    let hooks = install_portal_hooks(&decision, |_name, _slot| {
        calls += 1;
        None
    });
    assert_eq!(calls, 0, "unknown version must not call hook install at all");
    assert!(hooks.is_empty());
}

#[test]
fn not_installed_has_no_side_effects_empty_anchors_fail_closed() {
    // 未装插件等价于「没有解析到任何可信锚点」：空集合上装配判定恒不装、不写。
    let plan = boot::plan_for("1.62.3.3");
    let empty = AnchorSet::default();
    let decision = portal_wiring_decision(&plan, &empty);
    assert!(decision.install_slots().is_none(), "empty anchors must fail closed");
    let mut calls = 0usize;
    let hooks = install_portal_hooks(&decision, |_n, _s| {
        calls += 1;
        None
    });
    assert_eq!(calls, 0);
    assert!(hooks.is_empty());
}

#[test]
fn untrusted_gate_never_produces_installable_slots() {
    // 造一个命中落在 .rdata 的镜像：带闸门解析应得空锚点 → 装配判定不可装。
    let needle: &'static [u8] = b"portal_teleport";
    let mut image = vec![0u8; 0x1000];
    image[0x500..0x500 + needle.len()].copy_from_slice(needle);
    let info = ets2_xmas_portal::probe::image::PeInfo {
        is_64_bit: true,
        size_of_image: 0x8000,
        size_of_headers: 0x400,
        sections: vec![ets2_xmas_portal::probe::image::PeSection {
            name: ".rdata".to_string(),
            rva: 0x2000,
            virtual_size: 0x2000,
            raw_size: 0x2000,
            raw_ptr: 0x400,
            readable: true,
            executable: false,
            writable: false,
        }],
    };
    let module = ModuleImage::from_pe(0, &info);
    let trusted = TrustedAddresses::new(0, info.sections.clone());
    let needles: &'static [&'static [u8]] = Box::leak(vec![needle].into_boxed_slice());
    let specs: &'static [ets2_xmas_portal::probe::anchor::AnchorSpec] = Box::leak(
        vec![ets2_xmas_portal::probe::anchor::AnchorSpec {
            name: "portal_ui_lookup",
            needles,
        }]
        .into_boxed_slice(),
    );
    let anchors =
        resolve_anchors_checked(&image, &module, specs, 40, &trusted, AnchorOffsetBasis::FileOffset);
    let decision = portal_wiring_decision(&plan_for_tier1(), &anchors);
    assert!(
        decision.install_slots().is_none(),
        "untrusted anchor must not be installable"
    );
}

fn plan_for_tier1() -> boot::BootPlan {
    boot::plan_for("1.62.3.3")
}
