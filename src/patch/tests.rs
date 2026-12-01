//! 补丁引擎的回归测试：锚点自洽、旧副本按段迁移、开关可逆、失配降级。
//!
//! 这些用例直接对着 `super::` 的私有函数跑，故意不经过公开 API——
//! 出问题时它们指向的是"哪一段没对上"，而不是"整体失败"。

use super::*;

#[test]
fn patches_are_self_consistent() {
    for p in PATCHES {
        assert_ne!(p.old, p.new);
        assert!(!p.old.is_empty());
        // old 不得是 new 的子串：否则已打补丁的副本重跑 apply() 时，
        // contains(old) 仍为真，会把补丁再插一遍
        assert!(
            !p.new.contains(p.old),
            "补丁 {} 的 new 包含 old，可重入判定失效",
            p.name
        );
        // 反向同理：撤回要把 new 替换回 old，new 也不得是 old 的子串，
        // 否则 contains(new) 的撤回判定会在 pristine 状态误触发
        assert!(
            !p.old.contains(p.new),
            "补丁 {} 的 old 包含 new，撤回判定失效",
            p.name
        );
        // 补丁不得触碰权限判定
        for bad in ["isFeatureAllowed", "isPro", "getCurrentUser().plan"] {
            assert!(
                !p.new.contains(bad),
                "补丁 {} 触碰了权限判定 {}",
                p.name,
                bad
            );
        }
    }
}

#[test]
fn multi_chart_injection_matches_const() {
    // 注入脚本常量与补丁字面文本必须逐字一致，避免两处维护漂移
    let b = PATCHES
        .iter()
        .find(|p| p.group == Group::Charts)
        .expect("多图表补丁应在补丁集里");
    assert!(b.new.contains(MULTI_CHART_UNLOCK));
}

#[test]
fn study_on_study_injection_matches_const() {
    // 同上：指标叠加注入串常量与补丁字面文本逐字一致
    let s = PATCHES
        .iter()
        .find(|p| p.group == Group::StudyOnStudy)
        .expect("指标叠加补丁应在补丁集里");
    assert!(s.new.contains(STUDY_ON_STUDY_UNLOCK));
    // 注入串里不得出现双引号：它整体包在外层 executeJavaScript("...") 里
    assert!(!STUDY_ON_STUDY_UNLOCK.contains('"'));
}

#[test]
fn drawings_injection_matches_const() {
    // 绘图数量解锁脚本与补丁字面文本逐字一致；整串嵌在 executeJavaScript("…") 里，
    // 内部不得出现双引号（否则会提前闭合外层字符串）。
    let d = PATCHES
        .iter()
        .find(|p| p.group == Group::Drawings)
        .expect("绘图数量补丁应在补丁集里");
    assert!(d.new.contains(DRAWINGS_UNLOCK));
    assert!(!DRAWINGS_UNLOCK.contains('"'));
    // 锚点不得与其他补丁重复（重复会让先打上的那条吃掉另一条的锚点）
    for other in PATCHES.iter().filter(|p| p.name != d.name) {
        assert_ne!(other.old, d.old, "绘图数量锚点与 {} 重复", other.name);
    }
}

#[test]
fn disconnect_recovery_injection_matches_const() {
    // 断线自愈脚本与补丁字面文本必须逐字一致；且整串要嵌在双引号里，
    // 因此脚本内部不得出现双引号（否则会提前闭合 executeJavaScript("…")）。
    let p = PATCHES
        .iter()
        .find(|p| p.group == Group::Recover)
        .expect("断线自愈补丁应在补丁集里");
    assert!(p.new.contains(DISCONNECT_RECOVER));
    assert!(!DISCONNECT_RECOVER.contains('"'));
    // 弹窗消失后不应再被"藏起来"——旧行为已废弃
    assert!(!p.new.contains("display='none'"));
    // 界面语言跟随 TradingView 账号，不能只认中英文：抽查几条非中英词条
    for s in ["Verbindung wurde geschlossen", "接続を閉じました", "соединение закрыто", "연결이 종료되었습니다"] {
        assert!(DISCONNECT_RECOVER.contains(s), "断线文案缺少 {s}");
    }
    for s in ["Verbindung wiederherstellen", "再接続", "Переподключиться", "Reconectar"] {
        assert!(DISCONNECT_RECOVER.contains(s), "重连按钮文案缺少 {s}");
    }
    // 「获取更多连接 / Get more connections」是连接数付费墙的标题，不是断线文案：
    // 留着会把付费墙判成断线（找不到重连按钮 → 重载，最多 4 次）。已实测复现。
    assert!(
        !DISCONNECT_RECOVER.contains("获取更多连接"),
        "断线文案不能再吃付费墙标题"
    );
    assert!(
        !DISCONNECT_RECOVER.contains("Get more connections"),
        "断线文案不能再吃付费墙标题（en）"
    );
    // 但真正的断线句必须还在（否则自愈失效）
    assert!(DISCONNECT_RECOVER.contains("关闭了这个连接"));
    assert!(DISCONNECT_RECOVER.contains("We closed this connection"));
}

/// 历史注入文本（只隐藏版 / 只存内存计数的 v1 / 上一版开窗过滤）：apply() 必须能就地
/// 升级成当前文本，而不是报"锚点失配"。这是升级路径的回归测试。
/// 断线自愈那两条必须是"完整锚点段"——apply() 拿 p.new 整段去替换它。
/// 若只存脚本本体，替换后新段会嵌在脚本位置，得到重复的 handleDomReady，
/// 主进程加载即语法错误（真实踩过：TradingView 弹出只有 "Error" 的窗口）。
/// 开窗过滤那条不用整段：它的位置在 `return;` 与 `const o` 之间，替换的是整条语句。
#[test]
fn legacy_entries_are_full_segments() {
    for (name, legacy) in LEGACY {
        let p = PATCHES
            .iter()
            .find(|p| p.name == *name)
            .unwrap_or_else(|| panic!("{name}：LEGACY 指向了不存在的补丁"));
        assert_ne!(*legacy, p.new, "{name}：历史文本不能等于当前文本");
        if p.group != Group::Recover {
            // 两种注入形态，历史文本的构成不一样：
            // ① 在锚点中间插入条件（网络层拦截）：旧文本 = 锚点前段 + 插入 + 锚点后段，
            //    首尾两端都还在，都校验；
            // ② 在锚点末尾追加（页内注入把 `executeJavaScript(` 展开成 `executeJavaScript("…").catch(…)`）：
            //    `old` 本身就是 `new` 的前缀，尾部必然对不上，这类只校验首段。
            //    判据用「old 是不是 new 的前缀」，而不是给某个补丁开白名单。
            let head: String = p.old.chars().take(20).collect();
            // 插入型：尾段同样来自锚点，但锚点本身可能很短（`handleDomReadyForNonLocalFiles(){`
            // 只有 33 字符），取尾 20 会和插入点重叠。所以尾段改从**当前 new** 取——
            // 插入型补丁的尾部（`(0,u.Ow)().debug(` 这类落点）历史上是稳定的，
            // 一旦哪次改到尾部，这里会红，正好提醒补迁移时别只改中间。
            let tail: String = p
                .new
                .chars()
                .rev()
                .take(20)
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
                .collect();
            assert!(legacy.starts_with(&head), "{name}：历史文本的首段必须来自原锚点");
            if !p.new.starts_with(p.old) {
                assert!(legacy.ends_with(&tail), "{name}：历史文本的尾段必须来自原锚点");
            }
            continue;
        }
        assert!(
            legacy.starts_with(DOM_READY_HEAD),
            "{name}：必须以 handleDomReady 段开头"
        );
        // LEGACY 里的文本是历史版本写进副本的原样，段尾一律是 `this.url&&`
        // （URL 判断换写法是后来的事），所以这里只校验稳定的那半截。
        assert!(
            legacy.ends_with(RECOVER_URL_TAIL),
            "{name}：必须以原始锚点 this.url&& 结尾"
        );
        assert_eq!(
            legacy.matches("handleDomReady(){").count(),
            1,
            "{name}：只能含一处 handleDomReady"
        );
    }
}

/// 任意一版历史注入段（v1 内存计数 / v2 会话存储 / 以后的新版）都必须能按段边界
/// 整段换成当前脚本，而不是报"锚点失配"。这里用一个"既不是原始锚点、也不等于
/// 当前脚本"的段来模拟历史版本——这正是已装好的副本真实所处的状态。
#[test]
fn stale_recover_segment_is_migrated_whole() {
    let dir = std::env::temp_dir().join("tvx-patch-stale-segment-test");
    fs::create_dir_all(&dir).unwrap();
    let f = dir.join("index.js");

    let p = PATCHES
        .iter()
        .find(|p| p.group == Group::Recover)
        .expect("断线自愈补丁应在补丁集里");
    // 模拟旧版：等待序列不同（v2 就是这样）
    let stale = p.new.replace("var waits=[0,15000,60000,300000]", "var waits=[15000,60000,300000]");
    assert_ne!(stale, p.new, "模拟的历史脚本不能与当前脚本相同");

    let src: String = PATCHES
        .iter()
        .map(|q| if q.group == Group::Recover { stale.as_str() } else { q.new })
        .collect();
    fs::write(&f, &src).unwrap();

    // 开：整段换成当前脚本，且文件里只能剩一个 handleDomReady 段
    apply(&f, &Flags::default()).unwrap();
    let after = fs::read_to_string(&f).unwrap();
    assert!(!after.contains(&stale), "历史脚本应被整段换掉");
    assert!(after.contains(p.new), "应迁移成当前脚本");
    assert_eq!(
        after.matches(DOM_READY_HEAD).count(),
        1,
        "迁移后 handleDomReady 段必须只有一处"
    );
    assert_eq!(after.matches("this.url&&").count(), 1, "尾部锚点必须只有一处");
    assert!(is_patched(&f, &Flags::default()));

    // 幂等：再跑一次不应改动文件
    let before = fs::read_to_string(&f).unwrap();
    let report = apply(&f, &Flags::default()).unwrap();
    assert!(report.items.iter().all(|(_, st)| matches!(
        st,
        Status::AlreadyPatched | Status::Untouched
    )));
    assert_eq!(fs::read_to_string(&f).unwrap(), before);

    let _ = fs::remove_dir_all(&dir);
}
/// 老副本里残留的「页内推广浮层」注入必须整段收回壳。
///
/// 这段脚本 2026-11-26 下线：它靠「文案含几个套餐名 + 面积够大 + 祖先像弹窗」去猜，
/// 误伤自己打开的说明卡、又漏掉文案无关的投放。下线后若只删补丁不做迁移，已经装过
/// 旧版的用户，页面上还会继续跑这段脚本——所以 apply() 的 0c 段要把它收回空位。
#[test]
fn stale_promo_segment_is_retracted_to_shell() {
    let dir = std::env::temp_dir().join("tvx-patch-stale-promo-test");
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let f = dir.join("index.js");

    // 旧副本形态：壳的空位里塞着已下线的那段脚本
    let stale_guard = format!(
        "t.handleDomReady(),void t.executeJavaScript(\"{PROMO_GUARD}\").catch((()=>{{}}))"
    );
    let stale = DOM_READY_SHELL.replacen(SHELL_HOOK, &stale_guard, 1);
    assert_ne!(stale, DOM_READY_SHELL, "模拟的历史段不能与当前壳相同");

    let src: String = PATCHES
        .iter()
        .map(|q| if q.group == Group::Core { stale.as_str() } else { q.new })
        .collect::<Vec<_>>()
        .join("\n");
    fs::write(&f, &src).unwrap();

    let report = apply(&f, &Flags::default()).unwrap();
    assert!(report.failed.is_empty(), "不应有补丁失配：{:?}", report.failed);
    let after = fs::read_to_string(&f).unwrap();
    assert!(!after.contains("__tvxGuard"), "已下线的隐藏脚本必须被收回");
    assert!(!after.contains("data-tvx-hidden"), "隐藏标记不能再出现在页面脚本里");
    assert!(!after.contains("MutationObserver"), "不再按 DOM 变化猜推广");
    assert!(after.contains(SHELL_HOOK), "空位必须回填");
    assert!(core_shell_present(&after), "壳必须存在");
    assert_eq!(
        after.matches("t.__tvxDR=(t.__tvxDR||0)+1").count(),
        1,
        "壳必须只有一处"
    );
    assert_eq!(after.matches("browser view not ready, retrying").count(), 1);
    assert!(is_patched(&f, &Flags::default()));

    // 关掉「拦截广告弹窗」：壳照旧保留（断线自愈/绘图都靠它等视图就绪）
    let off = Flags { adblock: false, ..Flags::default() };
    apply(&f, &off).unwrap();
    let after = fs::read_to_string(&f).unwrap();
    assert!(after.contains(DOM_READY_SHELL), "关掉广告拦截后重试壳必须保留");
    assert!(after.contains(SHELL_HOOK), "空位必须还在");
    assert!(is_patched(&f, &off));

    let _ = fs::remove_dir_all(&dir);
}

/// 审计回归：关掉「拦截广告弹窗」（合并后的单一开关）不能把 dom-ready 重试壳一起关掉。
///
/// v0.1.6 初版把轮询壳写在「页内推广浮层」这条补丁里（当时的充值屏蔽组），
/// 于是用户只要关掉这一个开关，断线自愈 / 绘图 / 多图表的注入就退回
/// "首次 dom-ready 视图未就绪 → 整段短路且不重试"的老毛病。
/// 现在壳是恒开的 Core 补丁，这条用例把关系钉死。
#[test]
fn adblock_off_keeps_dom_ready_shell() {
    let dir = std::env::temp_dir().join("tvx-patch-shell-independence");
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let f = dir.join("index.js");

    let pristine: String = PATCHES
        .iter()
        .map(|p| p.old)
        .collect::<Vec<_>>()
        .join("\n");
    fs::write(&f, &pristine).unwrap();

    let off = Flags {
        adblock: false,
        ..Flags::default()
    };
    apply(&f, &off).unwrap();
    let after = fs::read_to_string(&f).unwrap();

    assert!(core_shell_present(&after), "关掉广告拦截后重试壳必须还在");
    assert!(after.contains(SHELL_HOOK), "壳里应留空位");
    // 其余注入照常（它们都排在壳后面，靠壳等视图就绪）
    for mark in ["__tvxRecover", "__tvxDraw", "_exposed_chartWidgetCollection"] {
        assert!(after.contains(mark), "关掉推广不应影响 {mark} 注入");
    }
    assert!(is_patched(&f, &off), "is_patched 应认为当前状态正确");

    // 再打开：壳仍只有一处，且不会把已下线的隐藏脚本补回来
    apply(&f, &Flags::default()).unwrap();
    let back = fs::read_to_string(&f).unwrap();
    assert!(!back.contains("__tvxGuard"), "已下线的脚本不允许被补回来");
    assert_eq!(back.matches("t.__tvxDR=(t.__tvxDR||0)+1").count(), 1);

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn legacy_injections_are_migrated_in_place() {
    let dir = std::env::temp_dir().join("tvx-patch-legacy-test");
    fs::create_dir_all(&dir).unwrap();
    let f = dir.join("index.js");

    for (name, legacy) in LEGACY {
        let mut src = String::new();
        for p in PATCHES {
            if p.name == *name {
                src.push_str(legacy);
            } else {
                src.push_str(p.new);
            }
        }
        fs::write(&f, &src).unwrap();

        // 开：历史脚本 → 当前脚本
        apply(&f, &Flags::default()).unwrap();
        let after = fs::read_to_string(&f).unwrap();
        assert!(!after.contains(legacy), "历史脚本应被替换掉");
        assert!(after.contains(DISCONNECT_RECOVER), "应升级成当前脚本");
        // 迁移必须整段替换：只换脚本本体会把新段嵌进脚本位置，
        // 生成两段 handleDomReady → 主进程语法错误、直接弹 Error 窗。
        assert_eq!(
            after.matches(DOM_READY_HEAD).count(),
            1,
            "迁移后 handleDomReady 段必须只有一处"
        );
        assert_eq!(after.matches("this.url&&").count(), 1, "尾部锚点必须只有一处");
        assert!(is_patched(&f, &Flags::default()));
    }

    // 关：当前脚本 → 原始锚点
    let recover = PATCHES
        .iter()
        .find(|p| p.group == Group::Recover)
        .expect("断线自愈补丁应在补丁集里");
    let off = Flags {
        auto_recover: false,
        ..Flags::default()
    };
    apply(&f, &off).unwrap();
    let after = fs::read_to_string(&f).unwrap();
    assert!(after.contains(recover.old), "关掉后应回到原始断点锚点");
    assert!(!after.contains(DISCONNECT_RECOVER));

    let _ = fs::remove_dir_all(&dir);
}
/// v2 形态（`handleDomReady()` 与注入直连）的老副本 → 现状（只有恒开壳）：
/// 段首是 `.on("dom-ready",(()=>{this.handleDomReady(),this.isBrowserViewValid()&&…`。
/// 这种老文本靠 old 精确匹配必然失配，0c 段必须认出起点、整段收回壳。
#[test]
fn v2_promo_segment_is_retracted_to_shell() {
    let dir = std::env::temp_dir().join("tvx-patch-promo-v2-test");
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let f = dir.join("index.js");

    let mut v2 = String::new();
    v2.push_str(PROMO_SEG_HEAD_V2);
    v2.push_str(PROMO_GUARD);
    v2.push_str(PROMO_SEG_END_MARK);
    v2.push_str("}))");

    let src: String = PATCHES
        .iter()
        .map(|q| if q.group == Group::Core { v2.as_str() } else { q.new })
        .collect::<Vec<_>>()
        .join("\n");
    fs::write(&f, &src).unwrap();

    let report = apply(&f, &Flags::default()).unwrap();
    assert!(report.failed.is_empty(), "不应有补丁失配：{:?}", report.failed);
    let after = fs::read_to_string(&f).unwrap();
    assert!(!after.contains(PROMO_SEG_HEAD_V2), "v2 段首应被换掉");
    assert!(core_shell_present(&after), "应迁移成壳（带就绪重试）");
    assert!(!after.contains("__tvxGuard"), "老脚本不应再留在页面上");
    assert_eq!(after.matches("browser view not ready, retrying").count(), 1);
    assert!(is_patched(&f, &Flags::default()));

    let _ = fs::remove_dir_all(&dir);
}

/// 上一版「页面开窗过滤」必须能就地迁移：副本里是"条件已插在 `return;` 与
/// `const o` 之间"的旧形态，原锚点已被拆开，靠精确匹配会判成锚点未命中，整批失败。
/// 两代旧文本都要认：v1 没拦 paywall，v2 连 paywall 一起拦（后者正是误伤手动点击的那版）。
#[test]
fn former_open_window_filter_is_migrated() {
    let dir = std::env::temp_dir().join("tvx-patch-openwin-test");
    fs::create_dir_all(&dir).unwrap();
    let f = dir.join("index.js");

    let p = PATCHES
        .iter()
        .find(|q| q.new.contains("const o={url:n};") && q.new.contains("promo"))
        .expect("开窗过滤补丁应在补丁集里");
    assert!(
        !p.new.contains("paywall") && !p.new.contains("pricing"),
        "开窗过滤不能再拦付费页——那是用户主动点开的"
    );

    for legacy in [LEGACY_OPEN_WINDOW_V1, LEGACY_OPEN_WINDOW_V2] {
        let src: String = PATCHES
            .iter()
            .map(|q| if q.name == p.name { legacy } else { q.new })
            .collect();
        fs::write(&f, &src).unwrap();

        let report = apply(&f, &Flags::default()).unwrap();
        assert!(report.failed.is_empty(), "不应有补丁失配：{:?}", report.failed);
        let after = fs::read_to_string(&f).unwrap();
        assert!(!after.contains(legacy), "旧文本应被替换：{legacy}");
        assert!(after.contains(p.new), "应迁移成当前文本");
        assert_eq!(after.matches(p.new).count(), 1);

        // 幂等
        apply(&f, &Flags::default()).unwrap();
        assert_eq!(fs::read_to_string(&f).unwrap(), after);
    }

    let _ = fs::remove_dir_all(&dir);
}

/// 退役的三条付费墙壳层补丁必须能从老副本里还原。
///
/// 它们的开关没变（仍属于「拦截广告弹窗」），走不到"开关关 → 撤回"那条分支，
/// 只有 `RETIRED` 这一遍能救。漏了的话，用户升级后点「Get real-time」还是没反应。
#[test]
fn retired_paywall_gates_are_restored() {
    let dir = std::env::temp_dir().join("tvx-patch-retired-test");
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let f = dir.join("index.js");

    // 模拟"改动前的副本"：其它补丁已打上，三条付费墙是拦截形态
    let mut src: String = PATCHES.iter().map(|p| p.new).collect();
    for (_, patched, _) in RETIRED {
        src.push_str(patched);
    }
    fs::write(&f, &src).unwrap();

    let report = apply(&f, &Flags::default()).unwrap();
    assert!(report.failed.is_empty(), "退役不应失败：{:?}", report.failed);
    let after = fs::read_to_string(&f).unwrap();
    for (name, patched, original) in RETIRED {
        assert!(!after.contains(patched), "{name} 的拦截形态应被撤掉");
        assert!(after.contains(original), "{name} 应还原成原文");
    }
    // 幂等
    apply(&f, &Flags::default()).unwrap();
    assert_eq!(fs::read_to_string(&f).unwrap(), after);

    let _ = fs::remove_dir_all(&dir);
}

/// 用一段含真实 old 锚点的临时文件，验证开关矩阵下的
/// 打上 / 撤回 / 幂等行为。合并后的「拦截广告弹窗」组含多条补丁，
/// 这里整组参与断言：一个开关必须同时管住网络层与壳层。
#[test]
fn apply_respects_flags_and_is_reversible() {
    let dir = std::env::temp_dir().join("tvx-patch-flag-test");
    fs::create_dir_all(&dir).unwrap();
    let f = dir.join("index.js");

    // pristine = 全部补丁 old 依序拼接（apply 按组应用组内全部补丁，
    // 所以每个 old 都必须恰好出现一次；old 之间互不包含已由
    // patches_are_self_consistent 覆盖）
    let pristine: String = PATCHES.iter().map(|p| p.old).collect();

    // 各功能组各取代表补丁，便于后半段断言
    let adblock: Vec<&Patch> = PATCHES
        .iter()
        .filter(|p| p.group == Group::AdBlock)
        .collect();
    assert!(
        adblock.len() >= 2,
        "拦截广告弹窗应同时包含网络层与壳层补丁，实际 {} 条",
        adblock.len()
    );
    let charts = PATCHES.iter().find(|p| p.group == Group::Charts).unwrap();
    let study = PATCHES
        .iter()
        .find(|p| p.group == Group::StudyOnStudy)
        .unwrap();
    let noauto = PATCHES
        .iter()
        .find(|p| p.group == Group::NoAutoUpdate)
        .unwrap();

    let write_pristine = |contents: &str| fs::write(&f, contents).unwrap();
    let read = || fs::read_to_string(&f).unwrap();

    // 1) 全开：全部打上，且是合法 UTF-8 侧无损（长度按替换对变化）
    write_pristine(&pristine);
    let report = apply(&f, &Flags::default()).unwrap();
    assert!(report
        .items
        .iter()
        .all(|(_, st)| *st == Status::Applied || *st == Status::AlreadyPatched));
    for p in &adblock {
        assert!(read().contains(p.new), "{} 应被打上", p.name);
    }
    assert!(read().contains(charts.new));
    assert!(read().contains(study.new));
    assert!(read().contains(noauto.new));

    // 2) 全关：可开关的组全部撤回。Auth 组恒开（多账号登录的前提），
    //    所以期望结果是「pristine + Auth 补丁」，而不是逐字 pristine。
    let all_off = Flags {
        adblock: false,
        charts_unlock: false,
        study_on_study: false,
        intraday_unlock: false,
        drawings_unlock: false,
        backtest_unlock: false,
        no_auto_update: false,
        auto_recover: false,
        alerts: false,
    };
    // 只有 Auth 组生效时的目标文本
    let keep_auth: String = PATCHES
        .iter()
        .map(|p| {
            if p.group == Group::Auth || p.group == Group::Core {
                p.new
            } else {
                p.old
            }
        })
        .collect();
    write_pristine(&read()); // 当前是已打状态，先按现状
    let report = apply(&f, &all_off).unwrap();
    assert!(report.items.iter().all(|(_, st)| matches!(
        st,
        Status::Reverted | Status::Untouched | Status::AlreadyPatched
    )));
    assert_eq!(read(), keep_auth, "撤回后应只剩恒开的 Auth + Core 补丁");
    for p in PATCHES
        .iter()
        .filter(|p| p.group == Group::Auth || p.group == Group::Core)
    {
        assert!(read().contains(p.new), "{} 应被恒开保留", p.name);
    }
    assert!(is_patched(&f, &all_off), "全关状态下 is_patched 应为真");

    // 3) 部分开关：只开图表解锁 —— 其余组未启用，charts 打上
    write_pristine(&read()); // 已回到 keep_auth
    let only_charts = Flags {
        adblock: false,
        charts_unlock: true,
        study_on_study: false,
        intraday_unlock: false,
        drawings_unlock: false,
        backtest_unlock: false,
        no_auto_update: false,
        auto_recover: false,
        alerts: false,
    };
    apply(&f, &only_charts).unwrap();
    let now = read();
    assert!(now.contains(charts.new));
    for p in PATCHES
        .iter()
        .filter(|p| {
            p.group != Group::Charts && p.group != Group::Auth && p.group != Group::Core
        })
    {
        assert!(!now.contains(p.new), "{} 不应被打上", p.name);
    }
    assert!(is_patched(&f, &only_charts));

    // 4) 幂等：同配置重跑应全部 AlreadyPatched/Untouched 且文件不变
    let before = read();
    let report = apply(&f, &only_charts).unwrap();
    assert!(report.items.iter().all(|(_, st)| matches!(
        st,
        Status::AlreadyPatched | Status::Untouched
    )));
    assert_eq!(read(), before);

    let _ = fs::remove_dir_all(&dir);
}

/// 报警功能的资源文件：开关打开时落盘、关闭时清干净、preload 桥幂等可逆。
#[test]
fn alerts_assets_are_written_and_removed() {
    let dir = std::env::temp_dir().join("tvx-alerts-assets-test");
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(dir.join("preload")).unwrap();
    let preload = dir.join("preload").join("platform-preload.js");
    fs::write(&preload, "console.log('x');\n").unwrap();

    // 只关心报警桥：两个守卫（推广 / 日内周期）关掉，这样全部关闭时才能逐字回原文
    // （守卫撤下时会在 preload 留一行清理，见下面的专项用例）
    let on = Flags {
        adblock: false,
        intraday_unlock: false,
        ..Flags::default()
    };
    install_assets(&dir, &on).unwrap();
    assert!(dir.join("tvx-alerts-engine.js").is_file(), "引擎脚本应落盘");
    assert!(dir.join("tvx-alerts-main.js").is_file(), "主进程模块应落盘");
    let p = fs::read_to_string(&preload).unwrap();
    assert_eq!(p.matches(PRELOAD_BRIDGE_MARK).count(), 1, "桥只应追加一次");
    assert!(p.contains("__TVX_ALERTS__"));

    // 幂等：重跑不应再追加一份桥
    install_assets(&dir, &on).unwrap();
    let p2 = fs::read_to_string(&preload).unwrap();
    assert_eq!(p2.matches(PRELOAD_BRIDGE_MARK).count(), 1);
    assert_eq!(p2, p, "重复执行不应改动 preload");

    let off = Flags {
        alerts: false,
        adblock: false,
        intraday_unlock: false,
        ..Flags::default()
    };
    install_assets(&dir, &off).unwrap();
    assert!(!dir.join("tvx-alerts-engine.js").exists(), "关闭后引擎脚本应删除");
    assert!(!dir.join("tvx-alerts-main.js").exists(), "关闭后主进程模块应删除");
    let p3 = fs::read_to_string(&preload).unwrap();
    assert!(!p3.contains(PRELOAD_BRIDGE_MARK), "关闭后桥应撤回");
    // 日内周期解锁也关着：preload 里会常驻一行清理（见该开关的专项用例），
    // 撤掉它之后必须逐字回官方原文。
    assert_eq!(
        strip_marked_line(&p3, INTRADAY_CLEAN_MARK),
        "console.log('x');\n",
        "撤回后应逐字还原"
    );

    // 再打开：能从关闭态恢复
    install_assets(&dir, &on).unwrap();
    assert!(fs::read_to_string(&preload)
        .unwrap()
        .contains(PRELOAD_BRIDGE_MARK));

    let _ = fs::remove_dir_all(&dir);
}

/// 推广守卫：跟着「拦截广告弹窗」开关落盘 / 撤回，且只写一次。
///
/// 这个守卫是"10 分钟自动弹出的无关闭按钮升级墙"的第一道拦截——它必须比页面脚本
/// 更早执行，所以只能放在 preload 里；写成 localStorage 的 feature toggle，
/// 页面那段 `isFeatureEnabled("tvd_paid_only_access")` 就恒为 false，定时器不挂。
#[test]
fn promo_guard_lives_in_preload_and_follows_adblock_flag() {
    let dir = std::env::temp_dir().join("tvx-promo-guard-test");
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(dir.join("preload")).unwrap();
    let preload = dir.join("preload").join("platform-preload.js");
    let original = "console.log('x');\n";
    fs::write(&preload, original).unwrap();

    // 只动广告拦截：报警桥和日内守卫都关掉，否则"撤干净等于原文"的断言会被它们干扰
    let on = Flags {
        adblock: true,
        alerts: false,
        intraday_unlock: false,
        ..Flags::default()
    };
    install_assets(&dir, &on).unwrap();
    let p = fs::read_to_string(&preload).unwrap();
    assert_eq!(p.matches(PROMO_GUARD_MARK).count(), 1, "守卫只应写一次");
    assert!(p.contains("forcefeaturetoggle.tvd_paid_only_access"));
    assert!(p.contains("\"false\""), "必须写成 false，页面才判为功能关闭");
    assert!(p.starts_with(original), "守卫只能追加，不能改写官方 preload");
    // 顶栏售卖胶囊守卫同属「拦截广告弹窗」，一起写入
    assert_eq!(
        p.matches(OFFER_BUTTON_GUARD_MARK).count(),
        1,
        "顶栏胶囊守卫只应写一次"
    );

    // 幂等
    install_assets(&dir, &on).unwrap();
    assert_eq!(fs::read_to_string(&preload).unwrap(), p);

    // 关掉广告拦截 → 守卫撤回。**但键已经写进 localStorage（持久化）**，
    // 只撤注入的话墙会一直被压着：开关写着"关"、行为却是"开"（2026-11-29 复查发现）。
    // 所以撤回时补一行清理，下次启动把键删掉，墙才真的回来。
    let off = Flags {
        adblock: false,
        alerts: false,
        intraday_unlock: false,
        ..Flags::default()
    };
    install_assets(&dir, &off).unwrap();
    let p_off = fs::read_to_string(&preload).unwrap();
    assert_eq!(p_off.matches(PROMO_GUARD_MARK).count(), 0, "守卫应撤回");
    assert_eq!(
        p_off.matches(OFFER_BUTTON_GUARD_MARK).count(),
        0,
        "顶栏胶囊守卫也应撤回"
    );
    assert_eq!(p_off.matches(PROMO_CLEAN_MARK).count(), 1, "要留一行清理");
    assert!(p_off.contains("removeItem"), "清理要真的删键，不是摆设");
    assert_eq!(
        strip_marked_line(
            &strip_marked_line(&p_off, PROMO_CLEAN_MARK),
            INTRADAY_CLEAN_MARK
        ),
        original,
        "撤掉两条清理行后必须与官方原文逐字一致"
    );

    // 再打开 → 清理行撤掉、守卫回来，且不同时存在两行
    install_assets(&dir, &on).unwrap();
    let p_on = fs::read_to_string(&preload).unwrap();
    assert_eq!(p_on.matches(PROMO_GUARD_MARK).count(), 1);
    assert_eq!(p_on.matches(PROMO_CLEAN_MARK).count(), 0, "开着时不该留着清理行");

    let _ = fs::remove_dir_all(&dir);
}

/// 顶栏售卖胶囊守卫：真跑一遍，确认「页面拿不到 offerButtonInfo、其余数据完好」。
///
/// 背景（2026-12-01）：图表页 HTML 里由服务端内联写入
/// `window.initData.offerButtonInfo = {offer_type:"cyber_monday", ...}`，
/// 顶栏据此渲染 `Cyber Monday` 胶囊（实测 112×28，链到 `/black-friday/`）。
/// 它不属于 `/api/v1/offers/` 那条数据链，网络层拦不到，只能让页面读不到这份数据。
///
/// 断言三件事：拿不到字段、别的字段没被动过、对象仍能被 `structuredClone`
/// （页面会把 initData 交给工作线程/iframe；Proxy 方案会在这里抛 DataCloneError）。
#[test]
fn offer_button_guard_actually_runs_in_node() {
    if std::process::Command::new("node").arg("--version").output().is_err() {
        eprintln!("跳过顶栏胶囊守卫验证：本机没有 node");
        return;
    }
    let dir = std::env::temp_dir().join("tvx-offer-button-node-test");
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let js = dir.join("probe.js");
    fs::write(
        &js,
        r#"const guard = process.argv[2];
global.window = {};
// 模拟 Electron：隔离世界里的 preload 只能借 webFrame 把代码投进主世界。
// 这里把 executeJavaScript 变成"立即在主世界执行"，因此守卫执行完，
// 主世界里的 window 就被装上了拦截（和真实运行时同一个调用形态）。
// 注意必须用 new Function 注入自己的 require：node 的模块作用域里 `require`
// 会被 CommonJS 的那个抢走，`require('electron')` 直接抛 MODULE_NOT_FOUND。
const fakeRequire = () => ({ webFrame: { executeJavaScript: (code) => {
  new Function('window', code)(global.window);
  return Promise.resolve();
} } });
new Function('require', 'window', guard)(fakeRequire, global.window);
// 页面内联脚本的真实形态：先整份赋值，再往上挂活动字段
window.initData = { theme: 'dark', content: { name: 'Unnamed' }, settings: {} };
window.initData.offerButtonInfo = { offer_type: 'cyber_monday', title: 'Cyber Monday' };
const got = window.initData.offerButtonInfo;
if (got !== undefined) { console.log('still readable: ' + JSON.stringify(got)); process.exit(4); }
// 页面是 `initData.offerButtonInfo && <Button/>` 这种真值判断，读到 undefined 就不渲染。
// 键名本身必须不出现在可枚举键里（Object.keys / 展开 / JSON.stringify 都看不到）。
if (Object.keys(window.initData).indexOf('offerButtonInfo') >= 0) {
  console.log('key leaked into enumerable keys'); process.exit(9);
}
if (window.initData.theme !== 'dark' || window.initData.content.name !== 'Unnamed') {
  console.log('broke other initData fields'); process.exit(5);
}
let cloned;
try { cloned = structuredClone(window.initData); }
catch (e) { console.log('structuredClone threw: ' + e.message); process.exit(6); }
if (cloned.offerButtonInfo !== undefined || cloned.theme !== 'dark') {
  console.log('clone leaked: ' + JSON.stringify(cloned)); process.exit(7);
}
// 页面即便整份重设 initData，也要继续被摘掉
window.initData = { theme: 'light', offerButtonInfo: { title: 'Black Friday' } };
if (window.initData.offerButtonInfo !== undefined || window.initData.theme !== 'light') {
  console.log('reassign not guarded'); process.exit(8);
}
console.log('ok');
"#,
    )
    .unwrap();

    let mut last: Option<std::process::Output> = None;
    for _ in 0..3 {
        let out = std::process::Command::new("node")
            .arg(&js)
            .arg(OFFER_BUTTON_GUARD_JS)
            .env_remove("NODE_OPTIONS")
            .env_remove("ELECTRON_RUN_AS_NODE")
            .output()
            .expect("node 启动失败");
        let quiet = out.stdout.is_empty() && out.stderr.is_empty();
        last = Some(out);
        if !quiet {
            break;
        }
    }
    let out = last.expect("至少跑过一次 node");
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success() && stdout.contains("ok"),
        "顶栏胶囊守卫行为不对：{}\n{}",
        stdout,
        String::from_utf8_lossy(&out.stderr)
    );
    let _ = fs::remove_dir_all(&dir);
}

/// 启动闪屏的档期素材：补丁锚点必须能在真实原文里命中，且撤回能还原。
///
/// 闪屏是本地窗口，素材靠 `Bm()` 按本地日期表挑（first-april / halloween /
/// black-friday / cyber-monday）。它不经过任何网络接口，所以只能改选材这一步。
#[test]
fn splash_campaign_art_is_neutralized() {
    let p = PATCHES
        .iter()
        .find(|q| q.name.contains("启动闪屏"))
        .expect("找不到闪屏档期补丁");
    assert_eq!(p.group, Group::AdBlock, "要跟着「拦截广告弹窗」开关走");
    // 真实 index.js 片段（2026-12-01，3.5.1.8500）：前后各留一点上下文，确认锚点没多/少括号
    const REAL_SAMPLE: &str =
        r#"eventTitle:"Cyber Monday"}],[5,Wm()]]);function Bm(){const e=Nm();return Vm.get(e)??Mm}let Um=[];"#;
    assert!(
        REAL_SAMPLE.contains(p.old),
        "old 在真实原文里必须能命中：{:?}",
        p.old
    );
    assert_eq!(
        REAL_SAMPLE.matches(p.old).count(),
        1,
        "锚点在真实原文里只能命中 1 处"
    );
    assert!(!p.new.contains(p.old), "new 不能包含 old，否则无法判定是否已打过");
    let patched = REAL_SAMPLE.replacen(p.old, p.new, 1);
    assert!(
        patched.contains(r#"function Bm(){return Mm}"#),
        "打完必须固定返回普通素材"
    );
    assert!(
        patched.contains(r#"eventTitle:"Cyber Monday""#),
        "日期表要原样留着，撤回时按 old 还原"
    );
    assert!(
        REAL_SAMPLE.replacen(p.old, p.new, 1).replacen(p.new, p.old, 1) == REAL_SAMPLE,
        "撤回必须逐字还原"
    );
}

/// 日内周期守卫：preload 里逐个关掉 `intraday_essential_<交易所>`。
///
/// 实测背景（2026-11-29）：服务端给 119 个交易所下发了 `intraday_essential_<EX>=1`，
/// 前端 `isIntradayExchangeRestricted()` 命中后 `_restrictIntradayInterval()` 把用户选的
/// 1m/5m 强制改成 `D`，并弹 "Unlock intraday intervals"（Basic → Essential）。
/// `isFeatureEnabled` 先读 `localStorage["forcefeaturetoggle.<name>"]`，写 `"false"`
/// 即判为功能关闭——这是应用自带的 `FeatureToggle.disableFeature` 通道。
#[test]
fn intraday_guard_lives_in_preload_and_follows_intraday_flag() {
    let dir = std::env::temp_dir().join("tvx-intraday-guard-test");
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(dir.join("preload")).unwrap();
    let preload = dir.join("preload").join("platform-preload.js");
    let original = "console.log('x');\n";
    fs::write(&preload, original).unwrap();

    // 关着的时候也要留一行清理——即使这是一份从没打过守卫的干净副本。
    // 理由是「关开关 → 重建副本」会换一份官方 preload：如果只在"看到守卫"时才补清理，
    // 档案里遗留的那 119 个 false 键就永远删不掉，开关写着关、分钟线却照样能看。
    let off_only = Flags {
        intraday_unlock: false,
        adblock: false,
        alerts: false,
        ..Flags::default()
    };
    install_assets(&dir, &off_only).unwrap();
    let p_clean = fs::read_to_string(&preload).unwrap();
    assert_eq!(p_clean.matches(INTRADAY_GUARD_MARK).count(), 0, "关着不该有守卫");
    assert_eq!(p_clean.matches(INTRADAY_CLEAN_MARK).count(), 1, "关着必须留一行清理");
    assert!(p_clean.contains("removeItem"), "清理要真的删键");
    assert_eq!(
        strip_marked_line(&p_clean, INTRADAY_CLEAN_MARK),
        original,
        "撤掉清理行后必须与官方原文逐字一致"
    );
    // 幂等：关着的状态重跑，preload 不变
    install_assets(&dir, &off_only).unwrap();
    assert_eq!(fs::read_to_string(&preload).unwrap(), p_clean);

    let on = Flags {
        intraday_unlock: true,
        adblock: false,
        alerts: false,
        ..Flags::default()
    };
    install_assets(&dir, &on).unwrap();
    let p = fs::read_to_string(&preload).unwrap();
    assert_eq!(p.matches(INTRADAY_GUARD_MARK).count(), 1, "守卫只应写一次");
    assert!(
        p.contains("forcefeaturetoggle.intraday_essential_"),
        "必须按交易所写 feature toggle"
    );
    assert!(p.contains("\"false\""), "写成 false 页面才判为功能关闭");
    assert!(p.starts_with(original), "守卫只能追加，不能改写官方 preload");

    // 幂等：同样的开状态重跑，preload 一个字节都不变
    install_assets(&dir, &on).unwrap();
    assert_eq!(fs::read_to_string(&preload).unwrap(), p, "重复执行不应改动 preload");

    // 守卫正文升级（老副本里还是旧版本）→ 要能就地换成新的，而不是"有标记就不管"
    let stale = format!(
        "{original}\n;(function(){{{INTRADAY_GUARD_MARK}var EX=[\"SSE\"];}})();\n"
    );
    fs::write(&preload, &stale).unwrap();
    install_assets(&dir, &on).unwrap();
    let upgraded = fs::read_to_string(&preload).unwrap();
    assert_eq!(upgraded.matches(INTRADAY_GUARD_MARK).count(), 1, "不能留下两份守卫");
    assert!(upgraded.contains("getItem(k)"), "旧正文要被替换成当前版本");
    assert!(!upgraded.contains("var EX=[\"SSE\"]"), "旧正文不该残留");

    // 关掉日内周期解锁 → 守卫撤回，并补一行清理把 localStorage 里那 119 个键删掉
    install_assets(&dir, &off_only).unwrap();
    let p_off = fs::read_to_string(&preload).unwrap();
    assert_eq!(p_off.matches(INTRADAY_GUARD_MARK).count(), 0, "守卫应撤回");
    assert_eq!(p_off.matches(INTRADAY_CLEAN_MARK).count(), 1, "要留一行清理");
    assert!(p_off.contains("removeItem"), "清理要真的删键，否则关掉开关限制也回不来");
    assert_eq!(
        strip_marked_line(&p_off, INTRADAY_CLEAN_MARK),
        original,
        "撤掉清理行后必须与官方原文逐字一致"
    );

    // 再打开 → 清理行撤掉、守卫回来
    install_assets(&dir, &on).unwrap();
    let p_on = fs::read_to_string(&preload).unwrap();
    assert_eq!(p_on.matches(INTRADAY_GUARD_MARK).count(), 1);
    assert_eq!(p_on.matches(INTRADAY_CLEAN_MARK).count(), 0, "开着时不该留着清理行");

    let _ = fs::remove_dir_all(&dir);
}

/// 清单必须覆盖用户实际会看的市场（A 股 / 港股 / 日股 / 英股 / 欧股 / 韩台澳），
/// 否则「日内周期解锁」对那个市场形同虚设。
#[test]
fn intraday_guards_cover_major_exchanges() {
    assert_eq!(INTRADAY_EXCHANGES.len(), 119, "实况清单是 119 个，数量变了要重新对账");
    assert_eq!(
        INTRADAY_EXCHANGES.len(),
        INTRADAY_EXCHANGES
            .iter()
            .collect::<std::collections::BTreeSet<_>>()
            .len(),
        "清单里有重复项"
    );
    for ex in ["SSE", "SZSE", "HKEX", "TSE", "LSE", "EURONEXT", "ASX", "KRX", "TWSE"] {
        assert!(
            INTRADAY_EXCHANGES.contains(&ex),
            "交易所清单缺 {ex}——服务端已对它下发 intraday_essential 限制"
        );
    }
    // 美股不收这条限制，清单里不该出现（误加的代价是关闭一个本来为真的开关）
    for ex in ["NASDAQ", "NYSE", "AMEX", "CME"] {
        assert!(
            !INTRADAY_EXCHANGES.contains(&ex),
            "{ex} 不在受限清单里，不应写进守卫"
        );
    }
    // 结构检查：循环写、值为字符串 false；清理行走 removeItem
    let guard = intraday_guard_js();
    let clean = intraday_clean_js();
    assert!(guard.contains("for(var i=0;i<EX.length;i++)"));
    assert!(guard.contains("\"false\""));
    assert!(clean.contains("for(var i=0;i<EX.length;i++)"));
    assert!(clean.contains("removeItem"));
    for ex in INTRADAY_EXCHANGES {
        assert!(guard.contains(&format!("\"{ex}\"")), "守卫漏了 {ex}");
        assert!(clean.contains(&format!("\"{ex}\"")), "清理漏了 {ex}");
    }
}

/// 生成出来的守卫脚本必须真的能跑：在 node 里对着假 localStorage 走一遍，
/// 119 个键全写 false、清理全删掉。纯字符串断言看不出 `format!` 少个括号这种错。
#[test]
fn intraday_scripts_actually_run_in_node() {
    if std::process::Command::new("node").arg("--version").output().is_err() {
        eprintln!("跳过日内守卫行为验证：本机没有 node");
        return;
    }
    let dir = std::env::temp_dir().join("tvx-intraday-node-test");
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let js = dir.join("probe.js");
    fs::write(
        &js,
        r#"const guard = process.argv[2], clean = process.argv[3];
const m = new Map();
global.window = { localStorage: {
  getItem: k => (m.has(k) ? m.get(k) : null),
  setItem: (k, v) => m.set(k, String(v)),
  removeItem: k => m.delete(k),
} };
if (typeof window === 'undefined') { console.log('no window'); process.exit(3); }
eval(guard);
const wrote = [...m.keys()].filter(k => k.startsWith('forcefeaturetoggle.intraday_essential_'));
const bad = [...m.entries()].filter(([, v]) => v !== 'false');
console.log('wrote=' + wrote.length + ' bad=' + bad.length);
if (wrote.length < 100 || bad.length) process.exit(4);
// 再跑一遍：值已正确就不再写（减少启动时的 localStorage 写放大）
let writes = 0;
const orig = window.localStorage.setItem;
window.localStorage.setItem = (k, v) => { writes++; orig(k, v); };
eval(guard);
console.log('second_run_writes=' + writes);
if (writes !== 0) process.exit(5);
eval(clean);
const left = [...m.keys()].filter(k => k.startsWith('forcefeaturetoggle.intraday_essential_'));
console.log('left=' + left.length);
if (left.length) process.exit(6);
console.log('ok');
"#,
    )
    .unwrap();

    let mut last: Option<std::process::Output> = None;
    for _ in 0..3 {
        let out = std::process::Command::new("node")
            .arg(&js)
            .arg(intraday_guard_js())
            .arg(intraday_clean_js())
            .env_remove("NODE_OPTIONS")
            .env_remove("ELECTRON_RUN_AS_NODE")
            .output()
            .expect("node 启动失败");
        let quiet = out.stdout.is_empty() && out.stderr.is_empty();
        last = Some(out);
        if !quiet {
            break;
        }
    }
    let out = last.expect("至少跑过一次 node");
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "守卫脚本行为不对：\n{stdout}\n{stderr}");
    assert!(stdout.contains("ok"), "脚本没跑完：{stdout}{stderr}");
    let _ = fs::remove_dir_all(&dir);
}

/// 两个 JS 资源的基本形态：引擎走 executeJavaScript（必须自执行），
/// 主进程模块必须注册 IPC 处理器。
#[test]
fn alerts_bundles_look_valid() {
    assert!(ALERTS_ENGINE_JS.contains("__TVX_ALERTS__"), "引擎要认 preload 桥");
    assert!(ALERTS_ENGINE_JS.contains("getAllStudies"), "引擎按图表指标列表配置");
    assert!(ALERTS_ENGINE_JS.contains("__tvxAlerts"), "引擎必须防重复注入");
    assert!(ALERTS_MAIN_JS.contains("ipcMain.handle"), "主进程模块要注册 IPC");
    assert!(ALERTS_MAIN_JS.contains("tvx-alerts:fire"), "触发通道名要固定");
    assert!(ALERTS_MAIN_JS.contains("executeJavaScript"), "主进程负责注入引擎");
    assert!(!ALERTS_MAIN_JS.contains("process.exit"), "主进程模块不得退出进程");

    // 报警设置的四段结构要与需求对齐（条件 / 周期和触发 / 消息 / 通知）
    for s in ["条件", "周期和触发", "消息", "通知"] {
        assert!(ALERTS_ENGINE_JS.contains(s), "设置页缺少分组：{s}");
    }
    // 条件必须与原生对话框一致：脚本 alertcondition 的名字在 metainfo.styles[plotId].title
    // （如 "Bullish Trend Shift"），数量与顺序来自 metainfo.plots 里 type=alertcondition 的条目。
    // 实测：alertcondition 不占数据列，靠同名/同方向输出列还原信号；colorer 占数据列但
    // 不在 valuesProvider 里；na 交替列用「出现/消失」表达。
    assert!(ALERTS_ENGINE_JS.contains("_metaInfo"), "条件要读指标的元数据");
    assert!(ALERTS_ENGINE_JS.contains("COL_TYPES"), "要按 plot 类型把不占数据列的条目分开");
    assert!(ALERTS_ENGINE_JS.contains("alertcondition"), "要识别脚本声明的 alertcondition");
    assert!(ALERTS_ENGINE_JS.contains("buildCond"), "alertcondition 要落到可读信号上");
    assert!(ALERTS_ENGINE_JS.contains("styles[cd.id]"), "条件名取自 styles[plotId].title");
    assert!(ALERTS_ENGINE_JS.contains("nameScore"), "条件与输出列要能按名字对账");
    assert!(ALERTS_ENGINE_JS.contains("isNaAlternating"), "上下轨这类 na 交替列要能当信号");
    assert!(ALERTS_ENGINE_JS.contains("evalChangedTo"), "colorer 状态列按「变为」求值");
    assert!(ALERTS_ENGINE_JS.contains("disappear"), "na 交替列要能用出现/消失表达");
    assert!(ALERTS_ENGINE_JS.contains("serverConds"), "要告诉用户脚本还有几个服务端条件");
    // 免费账号的客户端 metainfo 常常不带 alertcondition（技术报警是付费能力）。
    // 这时按**这个实例自己的脚本 id**读源码，把 alertcondition 的名字原样取出来，
    // 保证条件下拉仍是脚本真正声明的那几条，而不是一堆无关输出列。
    assert!(ALERTS_ENGINE_JS.contains("parsePineConds"), "要能从脚本源码解析条件名");
    assert!(ALERTS_ENGINE_JS.contains("pine-facade"), "要能取到脚本源码");
    assert!(ALERTS_ENGINE_JS.contains("needPine"), "元数据缺条件名时要走源码兜底");
    // 关键：一切条件名必须来自「图表上这个指标实例」。
    // 改名副本（如 "…SuperTrend [MergeAlerts]"）与公开版条件并不相同，按名字搜索会拉错脚本，
    // 所以：① 多来源读该实例的元数据（alertConditions 与 plots 可能只挂在其中一处）；
    //      ② 只按该实例的脚本 id 读源码；③ 明确禁止按名字去公开库猜。
    assert!(ALERTS_ENGINE_JS.contains("fetchSourceConds"), "要能按脚本 id 读它自己的源码");
    assert!(ALERTS_ENGINE_JS.contains("scriptId"), "要从元数据里取脚本 id");
    assert!(ALERTS_ENGINE_JS.contains("metaSources"), "要读图上这个实例自己的元数据");
    assert!(ALERTS_ENGINE_JS.contains("alertConditions"), "原生对话框的条件名就在 alertConditions 里");
    assert!(!ALERTS_ENGINE_JS.contains("pubscripts-suggest-json"),
        "条件名只能来自图上这个实例，不能按名字去公开脚本库猜");
    assert!(ALERTS_ENGINE_JS.contains("plotConds"), "读不到条件名时要用输出列兜底，不能空");
    assert!(ALERTS_ENGINE_JS.contains("输出列·过渡"), "读取期间要标明当前是过渡列表");
    // 报警列表照原生「警报」列表做：一行一条、细节展开；指标参数只显示可读项，
    // 绝不把 pineId / pineFeatures / in_0 / base64 长文本铺到列表里
    assert!(ALERTS_ENGINE_JS.contains("tvxa-arow"), "列表要用原生那种紧凑行");
    assert!(ALERTS_ENGINE_JS.contains("fmtThreshold"), "阈值显示要去掉多余的零并加千分位");
    assert!(ALERTS_ENGINE_JS.contains("in_\\d"), "指标参数要过滤 Pine 内部输入项");
    assert!(ALERTS_ENGINE_JS.contains("tvx-pine-conds"), "条件名要缓存，别每次开面板都请求");
    assert!(ALERTS_MAIN_JS.contains("tvx-alerts:dump"), "自检转储通道");
    // 周期/触发不单独设置，只标注与图表一致
    assert!(ALERTS_ENGINE_JS.contains("与图表一致"));
    assert!(!ALERTS_ENGINE_JS.contains("冷却（分钟"), "触发频次不再暴露给用户");
    // 占位符渲染与 OHLC 数据源
    assert!(ALERTS_ENGINE_JS.contains("renderTemplate"));
    assert!(ALERTS_ENGINE_JS.contains("mainSeries"));
    assert!(ALERTS_ENGINE_JS.contains("\\{\\{\\s*([a-zA-Z_][a-zA-Z0-9_]*)\\s*\\}\\}"));
    // 入口：右侧工具栏 + 品牌色悬浮胶囊
    assert!(ALERTS_ENGINE_JS.contains("right-toolbar"));
    assert!(ALERTS_ENGINE_JS.contains("tvxa-toolbar-btn"));
    // 邮件可按报警覆盖收发件人
    assert!(ALERTS_MAIN_JS.contains("emailFrom") && ALERTS_MAIN_JS.contains("emailTo"));
    assert!(ALERTS_MAIN_JS.contains("if (p.body) return p.body"), "邮件正文优先用模板渲染结果");
}

#[test]
fn wild_anchor_tolerates_renamed_identifiers() {
    // 压缩标识符随 webpack 重打包重排：通配锚点要能重新定位并保留新名字
    let src = "async function xQ(e,t){const n=(0,Ab.cD)().getLastFocusedWindow();";
    let pat = "async function {}(e,t){const n=(0,{}.{})().getLastFocusedWindow();";
    let hits = wild_find_all(src, pat);
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].1, vec!["xQ", "Ab", "cD"]);
    let to = wild_expand(
        "async function {}(e,t){return;const n=(0,{}.{})().getLastFocusedWindow();",
        &hits[0].1,
    );
    assert_eq!(
        to,
        "async function xQ(e,t){return;const n=(0,Ab.cD)().getLastFocusedWindow();"
    );
    // 通配只吃标识符字符，不能跨过标点乱匹配
    assert!(wild_find_all("async function f(){const n=0}", pat).is_empty());
}

#[test]
fn apply_degrades_per_patch_and_survives_renames() {
    let dir = std::env::temp_dir().join("tvx-patch-degrade-test");
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let idx = dir.join("index.js");

    // 用所有补丁的 old 拼出一份"原始" index.js。
    // 推广补丁的 old 只是壳内空位、不是独立语句，跳过（由 Core 的 old 提供落点）。
    let pristine: String = PATCHES
        .iter()
        .map(|p| p.old)
        .collect::<Vec<_>>()
        .join("\n");
    fs::write(&idx, &pristine).unwrap();

    let on = Flags::default();
    let first = apply(&idx, &on).unwrap();
    assert!(first.failed.is_empty(), "全开时不应有失败：{:?}", first.failed);
    assert!(first.items.iter().all(|(_, s)| *s == Status::Applied));

    // 幂等：再跑一次全部是"已打过"
    let second = apply(&idx, &on).unwrap();
    assert!(second
        .items
        .iter()
        .all(|(_, s)| *s == Status::AlreadyPatched));

    // 撤回：开关全关后逐条还原（Auth 恒开，跳过它）
    let off = Flags {
        adblock: false,
        charts_unlock: false,
        study_on_study: false,
        intraday_unlock: false,
        drawings_unlock: false,
        backtest_unlock: false,
        no_auto_update: false,
        auto_recover: false,
        alerts: false,
    };
    let third = apply(&idx, &off).unwrap();
    assert!(third.failed.is_empty(), "撤回不应失败：{:?}", third.failed);

    // 模拟上游重打包：压缩标识符全改名，字面锚点失配，通配锚点应接住
    let drifted = pristine
        .replace("(0,M.j9)()||op().checkForUpdates()", "(0,Wq.r8)()||tp().checkForUpdates()");
    assert!(drifted.contains("tp().checkForUpdates()"));
    fs::write(&idx, &drifted).unwrap();
    let fourth = apply(&idx, &on).unwrap();
    assert!(
        fourth.failed.is_empty(),
        "只改压缩标识符时不应报失配：{:?}",
        fourth.failed
    );
    let text = fs::read_to_string(&idx).unwrap();
    assert!(text.contains("(0,Wq.r8)()||!0||tp().checkForUpdates()"));

    // 真·结构变化（锚点彻底不存在）只让该条失败，其余照打
    let broken = pristine.replace("(0,M.j9)()||op().checkForUpdates()", "startupUpdateCheckV2()");
    fs::write(&idx, &broken).unwrap();
    let fifth = apply(&idx, &on).unwrap();
    assert!(fifth.failed.iter().any(|f| f.contains("自动更新")));
    assert!(!fifth.failed.iter().any(|f| f.contains("推广")));
    let text = fs::read_to_string(&idx).unwrap();
    let charts_new = PATCHES
        .iter()
        .find(|p| p.group == Group::Charts)
        .unwrap()
        .new;
    assert!(
        text.contains(charts_new),
        "一条锚点彻底消失不该拖累其它补丁"
    );

    let _ = fs::remove_dir_all(&dir);
}

/// 自检报告不能只说「补丁不完整」——用户拿着这句话无从下手。
/// 这里确认它能把没生效的补丁点名到具体功能。
#[test]
fn failing_patches_names_what_did_not_apply() {
    let dir = std::env::temp_dir().join("tvx-patch-failing-test");
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let idx = dir.join("index.js");

    let pristine: String = PATCHES
        .iter()
        .map(|p| p.old)
        .collect::<Vec<_>>()
        .join("\n");
    fs::write(&idx, &pristine).unwrap();

    let on = Flags::default();
    let before = failing_patches(&idx, &on);
    assert!(
        !before.is_empty(),
        "原始文件一条都没打，必须点名而不是只回一个 false"
    );
    // 点名要认得出来是哪条功能
    assert!(
        before.iter().any(|n| n.contains("多图表") || n.contains("绘图")),
        "点名应落到具体功能：{before:?}"
    );

    apply(&idx, &on).unwrap();
    assert!(
        failing_patches(&idx, &on).is_empty(),
        "全部打上之后不该再点名：{:?}",
        failing_patches(&idx, &on)
    );

    // 关掉某个开关后，该组补丁"必须在文件里不存在"才算通过，这里确认不会误报
    let off = Flags {
        adblock: false,
        ..Flags::default()
    };
    let _ = apply(&idx, &off).unwrap();
    assert!(failing_patches(&idx, &off).is_empty(), "关掉开关后不该误报");

    let _ = fs::remove_dir_all(&dir);
}


/// 门禁：任何补丁文本里都不许再出现"隐藏已渲染 DOM"的做法。
///
/// 2026-11-26 下线了「页内推广浮层插入即拦截」：它靠「文案含几个套餐名 + 面积够大 +
/// 祖先像弹窗」猜，误伤自己打开的说明卡、又漏掉文案无关的投放。这条用例把门钉死，
/// 防止哪天又被加回来。
#[test]
fn no_dom_hiding_injection_remains() {
    let banned = ["display','none'", "display', 'none'", "MutationObserver", "data-tvx-hidden", "__tvxGuard"];
    for p in PATCHES {
        for b in banned {
            assert!(
                !p.new.contains(b),
                "补丁「{}」里出现了 {} —— 按文案/面积隐藏已渲染内容会误伤，别再这样拦",
                p.name,
                b
            );
        }
    }
}

/// 误拦回归：把广告拦截那条正则原文取出来，交给 node 跑真实语料。
///
/// 两个方向都要对：推广数据必须拦住，同一个域名下的正常接口必须放行。
/// 用 eval 拼回**字面量**而不是 new RegExp —— 后者里 `/` 不需要转义，
/// 「把 / 写进 /…/ 却没转义」这种致命错误会被它放过（2026-11-27 踩过）。
#[test]
fn adblock_regex_blocks_promo_feed_only() {
    let p = PATCHES
        .iter()
        .find(|q| q.new.contains("onBeforeRequest"))
        .expect("广告域名补丁应在补丁集里");
    let body = p
        .new
        .split_once("cancel:/")
        .and_then(|(_, r)| r.split_once("/.test("))
        .map(|(b, _)| b)
        .expect("补丁文本里找不到 onBeforeRequest 的正则字面量");

    if std::process::Command::new("node").arg("--version").output().is_err() {
        eprintln!("跳过误拦回归：本机没有 node");
        return;
    }
    let dir = std::env::temp_dir().join("tvx-adblock-corpus2");
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let js = dir.join("corpus.js");
    fs::write(&js, ADBLOCK_CORPUS_JS).unwrap();

    // 子进程根本没跑起来时 stdout/stderr 全空 —— 那不是"拦错了"，常见原因是父进程
    // 环境里的 NODE_OPTIONS / ELECTRON_RUN_AS_NODE 被它继承（沙箱、CI、装过 node 的
    // 开发机都有），node 起手就退出。脚本每条分支都 console.log，所以**真失败一定带
    // 输出**：只在"零输出"时重跑，绝不放过真的误拦/漏拦。
    let mut last: Option<std::process::Output> = None;
    for _ in 0..3 {
        let out = std::process::Command::new("node")
            .arg(&js)
            .arg(body)
            .env_remove("NODE_OPTIONS")
            .env_remove("ELECTRON_RUN_AS_NODE")
            .output()
            .expect("node 启动失败");
        let quiet = out.stdout.is_empty() && out.stderr.is_empty();
        last = Some(out);
        if !quiet {
            break;
        }
    }
    let out = last.expect("至少跑过一次 node");
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "误拦/漏拦：\n{stdout}\n{stderr}");
    assert!(stdout.contains("ok"), "语料没跑完：{stdout}{stderr}");
    let _ = fs::remove_dir_all(&dir);
}

/// 语料：左边是必须拦住的广告/推广，右边是必须放行的正常流量。
const ADBLOCK_CORPUS_JS: &str = r#"
const body = process.argv[2];
let A;
try { A = eval('/' + body + '/'); } catch (e) { console.log('正则本身解析失败: ' + e.message); process.exit(2); }

const mustBlock = [
  'https://cn.tradingview.com/api/v1/offers/',
  'https://www.tradingview.com/api/v1/offers/?locale=zh',
  // 同一份活动 feed 的其它写法：不许因为换了尾斜杠/查询串就漏过去
  'https://cn.tradingview.com/api/v1/offers',
  'https://cn.tradingview.com/api/v1/offers?locale=zh&device=desktop',
  'https://cn.tradingview.com/api/v1/offers/active/?limit=3',
  'https://pagead2.googlesyndication.com/pagead/js/adsbygoogle.js',
  'https://doubleclick.net/pixel.gif',
  'https://trc.taboola.com/collect',
  'https://cdn.taboola.com/libtrc/loader.js',
  'https://ads.rubiconproject.com/ad/1234',
  // 10 分钟自动弹、没有关闭按钮的桌面端升级墙（模块名固定，hash 会变）
  'https://static.tradingview.com/static/bundles/paywall-desktop-paid-only-access.c3835cd5e441dceaffeb.js',
  'https://static.tradingview.com/static/bundles/paywall-desktop-paid-only-access.js',
  // 加载图表即自动弹（实测 4.9s）的「脚本计算超时」整屏墙，没有关闭按钮
  'https://static.tradingview.com/static/bundles/paywall-script-calculation-time.7558c9639c1e23eda8d8.js',
  'https://static.tradingview.com/static/bundles/paywall-script-calculation-time.js'
];

const mustPass = [
  'https://cn.tradingview.com/chart/3c2rLYX0/',
  'https://cn.tradingview.com/api/v1/symbols_list/colored/?source=web-tvd',
  'https://cn.tradingview.com/api/v1/symbols_list/active/?source=web-tvd',
  'https://cn.tradingview.com/api/v1/study-templates',
  // 活动落地页是用户自己点开的页面，不是数据源——不能连坐拦掉
  'https://cn.tradingview.com/black-friday/?utm_source=header_offer_button',
  'https://cn.tradingview.com/pricing/?feature=realtime',
  'https://cn.tradingview.com/api/v1/brokers/trading_panel',
  'https://static.tradingview.com/static/bundles/paywall-ad-free.19a2e325.js',
  // 用户自己点「升级」才会打开的墙，必须放行（这些是主动操作，不是自动推广）
  'https://static.tradingview.com/static/bundles/paywall-multiple-charts.abc123.js',
  'https://static.tradingview.com/static/bundles/paywall-study-on-study.abc123.js',
  // 名字相近但不是那面自动墙，别连坐
  'https://static.tradingview.com/static/bundles/paywall-script-execution-on-history-bar.abc123.js',
  'https://cn.tradingview.com/desktop/paywall/?feature=desktopPaidOnlyAccess',
  'https://auth.tradingview.com/accounts/tvd/connect/?locale=zh_CN&key=abc',
  'https://www.tradingview.com/x/AbCdEf12/'
];

const bad = [];
mustBlock.forEach(u => { if (!A.test(u)) bad.push('漏拦: ' + u); });
mustPass.forEach(u => { if (A.test(u)) bad.push('误拦: ' + u); });

if (bad.length) { console.log(bad.join('\n')); process.exit(1); }
console.log('ok');
"#;

/// 回测增强：注入串与补丁字面文本逐字一致；补的是**付费档同形的空对象**，
/// 且不含 `DEEP_HISTORY_BACKTEST`——深回测走独立 WebSocket、由服务端签发数据，
/// 客户端把 flag 打开只会得到「按钮能点、点了报错」，比不解锁更糟（实测见补丁注释）。
#[test]
fn backtest_injection_matches_const() {
    let p = PATCHES
        .iter()
        .find(|q| q.group == Group::Backtest)
        .expect("回测增强补丁应在补丁集里");
    assert!(p.new.contains(BACKTEST_UNLOCK));
    assert!(
        !BACKTEST_UNLOCK.contains('"'),
        "整串嵌在 executeJavaScript(\"…\") 里"
    );
    // 只有 `BACKTESTING_EXTENDED_METRICS` 真正对用户可见（14 个报告字段从锁变成数值）；
    // 导出那两个 key 判定能翻但界面没按钮，2026-11-26 起不再补。
    assert!(BACKTEST_UNLOCK.contains("BACKTESTING_EXTENDED_METRICS"));
    for k in [
        "BACKTESTING_EXPORT_CSV",
        "BACKTESTING_EXPORT_XLSX",
        "BAR_DETALIZATION",
        "SCRIPT_EXECUTION_ON_HISTORY_BARS",
        "DEEP_HISTORY_BACKTEST",
    ] {
        assert!(
            !BACKTEST_UNLOCK.contains(k),
            "{k} 没有用户可见效果或由服务端强制，不能由客户端打开"
        );
    }
    // 值必须是空对象：这是付费档在套餐表里的原样，不是"随手一个真值"
    assert!(BACKTEST_UNLOCK.contains("if(!f[FE[j]])f[FE[j]]={}"));
    // free 档没有 extends，getProductFeaturesConfig 返回的就是表本身
    assert!(BACKTEST_UNLOCK.contains("getProductFeaturesConfig('free')"));
    // 锚点不得与其他补丁重复（重复会让先打上的那条吃掉另一条的锚点）
    for other in PATCHES.iter().filter(|q| q.name != p.name) {
        assert_ne!(other.old, p.old, "回测增强锚点与 {} 重复", other.name);
    }
}

/// adblock 的锚点不能依赖压缩后的标识符（`Zu` 这类名字每个构建都可能变）。
///
/// 2026-11-27 用户上报：同一个 3.5.1.8500，其余 13 条全命中，只有这条报
/// 「锚点未命中」。原因是上游重新构建时把 `will-download` 的处理函数从 `Zu`
/// 改成了别的名字 —— 锚点里写着 `,Zu)` 就必然失配。
///
/// 已实测复现与修复：把原始 index.js 里的 `e.on("will-download",Zu)` 换成 `Zx`
/// 后，旧锚点只挂这一条（报错文本与用户截图一字不差），新锚点 14/14 全命中。
/// 老副本兼容：已经用上一版（0.1.5）打过的副本，文本尾部是 `,e.on("will-download",Zu)`。
///
/// 新锚点把可变的压缩标识符截掉了（收在 `,`），所以它必须是**老文本的前缀**——
/// 否则升级用户会看到「锚点未命中」，网络层那一条整条掉线（用户 3.5.1.8500 上就是这样）。
/// 这里直接拿"上一版的完整文本"走一遍 apply，确认它被判为已打过、撤回也能还原。
#[test]
fn adblock_accepts_copy_patched_by_previous_release() {
    let adblock = PATCHES
        .iter()
        .find(|p| p.name.contains("广告域名"))
        .expect("找不到 adblock 补丁");
    let pristine: String = PATCHES.iter().map(|p| p.old).collect::<Vec<_>>().join("\n");
    let dir = std::env::temp_dir().join("tvx-adblock-upgrade-test");
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let idx = dir.join("index.js");

    // 上一版打进去的形态（尾部带 `Zu)` + 后文），正是用户机器上的老副本
    let prev_patched = format!("{}Zu),await Za()", adblock.new);
    fs::write(&idx, pristine.replacen(adblock.old, &prev_patched, 1)).unwrap();

    let on = Flags::default();
    let r = apply(&idx, &on).unwrap();
    assert!(r.failed.is_empty(), "老副本升级不该失败：{:?}", r.failed);
    let st = r
        .items
        .iter()
        .find(|(n, _)| *n == adblock.name)
        .map(|(_, s)| *s)
        .expect("报告里应有 adblock");
    assert_eq!(st, Status::AlreadyPatched, "老文本里含新锚点，应识别为已打过");

    // 撤回：交回原始锚点，客户端自己的下载处理函数原样保留
    let off = Flags { adblock: false, ..Flags::default() };
    let r = apply(&idx, &off).unwrap();
    assert!(r.failed.is_empty(), "撤回不该失败：{:?}", r.failed);
    let text = fs::read_to_string(&idx).unwrap();
    assert!(
        text.contains(r#"e.on("will-download",Zu)"#),
        "撤回后必须回到原文形态，不能把客户端下载处理函数弄丢"
    );

    // 更老的几版注入（LEGACY V1/V2/V3）同样要能就地升级：它们尾部也带 `Zu)`
    for legacy in [LEGACY_ADBLOCK_V1, LEGACY_ADBLOCK_V2, LEGACY_ADBLOCK_V3] {
        let old_text = format!("{legacy}Zu),await Za()");
        fs::write(&idx, pristine.replacen(adblock.old, &old_text, 1)).unwrap();
        let r = apply(&idx, &on).unwrap();
        assert!(r.failed.is_empty(), "旧版注入升级失败：{:?}", r.failed);
        let text = fs::read_to_string(&idx).unwrap();
        assert!(text.contains(adblock.new), "旧版注入没被换成当前版本");
        assert!(
            text.contains(r#"e.on("will-download",Zu)"#),
            "迁移时把下载处理函数弄坏了"
        );
        assert_eq!(
            text.matches("onBeforeRequest").count(),
            old_text.matches("onBeforeRequest").count(),
            "迁移后不该多出第二层拦截"
        );
    }

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn adblock_anchor_ignores_minified_identifier() {
    let adblock = PATCHES
        .iter()
        .find(|p| p.name.contains("广告域名"))
        .expect("找不到 adblock 补丁");
    for (label, text) in [("old", adblock.old), ("new", adblock.new)] {
        assert!(
            !text.contains(",Zu)"),
            "{label} 里还写着压缩标识符 Zu：上游一改名这条补丁就必然失配"
        );
    }
    // 只查 `,Zu)` 还不够：2026-11-28 手抖过一次，尾部写成 `,e.on("will-download",)`
    // （多一个右括号），任何版本都对不上、构建直接报锚点未命中，而上面那条断言照样绿。
    // 拿真实原文片段做正向断言，两种错法（留着 Zu / 多括号）都会在这里挂掉。
    const REAL_ORIG_SAMPLE: &str =
        r#"r({cancel:!1,requestHeaders:e.requestHeaders})})),e.on("will-download",Zu),await Za().setPlatformTheme()"#;
    assert!(
        REAL_ORIG_SAMPLE.contains(adblock.old),
        "old 在真实原文里必须能命中（尾部不能多括号、不能带压缩标识符）：{:?}",
        adblock.old
    );
    let replaced = REAL_ORIG_SAMPLE.replacen(adblock.old, adblock.new, 1);
    assert!(
        replaced.contains(r#""will-download",Zu)"#),
        "替换后客户端自己的下载处理函数必须原样留着"
    );
    for (name, legacy) in LEGACY {
        if name.contains("广告域名") {
            assert!(!legacy.contains(",Zu)"), "LEGACY 里还写着 Zu，老副本迁移同样会失配");
        }
    }
}


/// 上游把限制去掉 / 提高额度之后，注入脚本不能变成新的限制。
///
/// 这是最容易被忽略的反向风险：解锁脚本都是「把上限改大」「把 gate 改成透传」，
/// 一旦上游某天自己放开了（免费档给 200 个图表、child_limit 给 200、
/// drawingsLimit 直接返回 null），无条件的 `return 99` / `= 99` 反而会把用户按回旧额度。
/// 所以三条注入都要做到「只升不降」，没有限制时干脆不碰。
///
/// 顺带验证 dom-ready 壳：上游把 `isBrowserViewValid` 改名或让它抛错时，
/// 壳必须退化到「直接调 handleDomReady」，否则页面注入会整批消失（比少个功能严重得多）。
#[test]
fn injections_stay_safe_when_upstream_removes_limits() {
    if std::process::Command::new("node")
        .arg("--version")
        .output()
        .is_err()
    {
        eprintln!("跳过注入行为验证：本机没有 node");
        return;
    }
    let dir = std::env::temp_dir().join("tvx-inject-safe-test");
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let js = dir.join("probe.js");
    fs::write(
        &js,
        r##"'use strict';
const [MULTI, STUDY, DRAW, SHELL] = process.argv.slice(2);
const fails = [];
const check = (name, cond) => { if (!cond) fails.push(name); };

// ---------- 1) 多图表：已有更高上限时不得压低 ----------
const multi = (limit) => {
  const c = { _checkProFeature: () => 'denied', _planChartsLimit: () => limit };
  global.window = { _exposed_chartWidgetCollection: c };
  eval(MULTI);
  return c;
};
{
  const c = multi(200);
  check('多图表把已放开的 200 压回去了', c._planChartsLimit() === 200);
  check('多图表没解除 _checkProFeature', c._checkProFeature('x') === 'x');
  check('多图表没把 2 提到 99', multi(2)._planChartsLimit() === 99);
  check('多图表给「本来没有 _planChartsLimit」的实例凭空造了个方法', (() => {
    const d = { _checkProFeature: () => 'denied' };
    global.window = { _exposed_chartWidgetCollection: d };
    eval(MULTI);
    return !('_planChartsLimit' in d);
  })());
}

// ---------- 2) 指标叠加：child_limit 已更大时不得改小 ----------
const study = (limit) => {
  const cfg = { limit: 800 };
  if (limit !== undefined) cfg.child_limit = limit;
  const mod = { getConfig: (k) => (k === 'STUDY_ON_STUDY' ? cfg : null) };
  const rq = () => mod;
  rq.m = { '86528': 'child_limit getConfig:' };
  global.window = { webpackChunkprobe: { push: (a) => a[2](rq) } };
  eval(STUDY);
  return cfg.child_limit;
};
check('指标叠加把已放开的 200 压回 99', study(200) === 200);
check('指标叠加没把 2 提到 99', study(2) === 99);
check('指标叠加没补上缺失的 child_limit', study(undefined) === 99);

// ---------- 3) 绘图：本来没限制就别碰 ----------
const draw = (fn) => {
  const raw = { drawingsLimit: fn };
  const w = { model: () => ({ model: () => raw }) };
  global.window = {
    _exposed_chartWidgetCollection: { activeChartWidget: { value: () => w } },
  };
  eval(DRAW);
  return raw;
};
{
  const unlimited = () => null;
  check('绘图把「本来就没限制」的方法替换掉了', draw(unlimited).drawingsLimit === unlimited);
  check('绘图没解除真的 50 条限制', draw(() => 50).drawingsLimit() === null);
}

// ---------- 4) dom-ready 壳：验证方法缺失/抛错也要调 handleDomReady ----------
{
  const realST = global.setTimeout;
  let scheduled = 0;
  global.setTimeout = (fn, ms) => { scheduled++; return 0; };
  const run = (ctx) => {
    let handler = null;
    const emitter = { on(ev, fn) { handler = fn; return this; } };
    const outer = new Function('emitter', 'return eval("emitter" + arguments[1])');
    // 直接 eval 才能保留词法 this：这里把 ctx 作为 this 调用外层函数
    function bind() { eval('emitter' + SHELL); }
    bind.call(ctx);
    handler();
  };
  let called = 0;
  run({ handleDomReady() { called++; } });
  check('验证方法不存在时没调 handleDomReady', called === 1);
  called = 0;
  scheduled = 0;
  run({ handleDomReady() { called++; }, isBrowserViewValid() { throw new Error('boom'); } });
  check('验证方法抛错时没退化调 handleDomReady', called === 1);
  check('验证方法抛错后陷入了重试', scheduled === 0);
  called = 0;
  run({ handleDomReady() { called++; }, isBrowserViewValid() { return true; } });
  check('验证通过时没调 handleDomReady', called === 1);
  // handleDomReady 自己抛错（页面注入出问题）时只能调一次：
  // 把它当成"未就绪"去重试会把注入重复执行上千次，比一次失败严重得多。
  called = 0;
  scheduled = 0;
  run({ handleDomReady() { called++; throw new Error('inject boom'); } });
  check('handleDomReady 抛错后被重复调用', called === 1);
  check('handleDomReady 抛错后仍安排了重试', scheduled === 0);
  global.setTimeout = realST;
}

if (fails.length) {
  console.log('FAIL ' + fails.join(' | '));
  process.exit(1);
}
console.log('ok');
"##,
    )
    .unwrap();

    let mut last: Option<std::process::Output> = None;
    for _ in 0..3 {
        let out = std::process::Command::new("node")
            .arg(&js)
            .arg(MULTI_CHART_UNLOCK)
            .arg(STUDY_ON_STUDY_UNLOCK)
            .arg(DRAWINGS_UNLOCK)
            .arg(DOM_READY_SHELL)
            .env_remove("NODE_OPTIONS")
            .env_remove("ELECTRON_RUN_AS_NODE")
            .output()
            .expect("node 启动失败");
        let quiet = out.stdout.is_empty() && out.stderr.is_empty();
        last = Some(out);
        if !quiet {
            break;
        }
    }
    let out = last.expect("至少跑过一次 node");
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        out.status.success(),
        "上游放开限制时注入脚本表现不对：\n{stdout}\n{stderr}"
    );
    assert!(stdout.contains("ok"), "脚本没跑完：{stdout}{stderr}");
    let _ = fs::remove_dir_all(&dir);
}

/// preload 里最多会同时挂四段注入：报警桥、推广守卫、日内守卫、日内清理。
///
/// 撤回时必须"删哪一行就连它前面那个注入换行一起收"，否则夹在中间的那段删掉后
/// 会留下前后两个空行，而尾部收空行的老写法碰不到中间——开关几次 preload 就攒出一串
/// 空行，永远回不到官方原文。老 `strip_bridge` 正是这个毛病（2026-11-29 复查抓出：
/// 桥在中间时，关闭态的 preload 变成 `原文\n\n\n<清理行>`）。
#[test]
fn preload_blocks_do_not_accumulate_blank_lines() {
    let dir = std::env::temp_dir().join("tvx-preload-blank-test");
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(dir.join("preload")).unwrap();
    let preload = dir.join("preload").join("platform-preload.js");
    let original = "console.log('x');\n";
    fs::write(&preload, original).unwrap();

    let all_on = Flags::default();
    let all_off = Flags {
        alerts: false,
        adblock: false,
        intraday_unlock: false,
        ..Flags::default()
    };

    install_assets(&dir, &all_on).unwrap();
    let on1 = fs::read_to_string(&preload).unwrap();
    for (label, mark) in [
        ("报警桥", PRELOAD_BRIDGE_MARK),
        ("推广守卫", PROMO_GUARD_MARK),
        ("日内守卫", INTRADAY_GUARD_MARK),
    ] {
        assert_eq!(on1.matches(mark).count(), 1, "{label} 应恰好一份");
    }
    assert_eq!(on1.matches(INTRADAY_CLEAN_MARK).count(), 0, "开着时不该有清理行");

    for round in 0..3 {
        install_assets(&dir, &all_off).unwrap();
        let off = fs::read_to_string(&preload).unwrap();
        assert_eq!(off.matches(PRELOAD_BRIDGE_MARK).count(), 0, "第{round}轮：桥没撤掉");
        assert_eq!(off.matches(PROMO_GUARD_MARK).count(), 0, "第{round}轮：推广守卫没撤掉");
        assert_eq!(off.matches(INTRADAY_GUARD_MARK).count(), 0, "第{round}轮：日内守卫没撤掉");
        assert_eq!(
            off.matches(INTRADAY_CLEAN_MARK).count(),
            1,
            "第{round}轮：应只留一行日内清理"
        );
        // 推广守卫刚才真的挂过，所以它的清理行也必须补上（否则墙会被一直压着）
        assert_eq!(
            off.matches(PROMO_CLEAN_MARK).count(),
            1,
            "第{round}轮：推广清理行缺失"
        );
        assert!(
            !off.contains("\n\n\n"),
            "第{round}轮：preload 攒出了连续空行：{:?}",
            &off[..off.len().min(80)]
        );
        assert_eq!(
            strip_marked_line(
                &strip_marked_line(&off, PROMO_CLEAN_MARK),
                INTRADAY_CLEAN_MARK
            ),
            original,
            "第{round}轮：撤掉清理行后必须与官方原文逐字一致"
        );

        install_assets(&dir, &all_on).unwrap();
        let on = fs::read_to_string(&preload).unwrap();
        assert_eq!(on, on1, "第{round}轮：重新打开后应与首次完全一致（不漂移）");
    }

    let _ = fs::remove_dir_all(&dir);
}
