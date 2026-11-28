//! 原生凭据库往返（仅桌面平台）。
//!
//! 为什么单独成文件：`set_default_credential_builder` 是**进程级全局**设置，而
//! `tests/common/mod.rs` 会在 `test_ctx()` 里把它换成共享内存后端（供逻辑类用例
//! 使用，见该文件说明）。若本用例与那些用例同处一个测试二进制，同进程内并发执行时
//! 它究竟跑在原生凭据库还是内存后端上，取决于线程调度——那会让「原生后端可用」
//! 这一结论变得不确定。独立成文件即独立进程，全局设置互不干扰，语义恒定。
//!
//! 覆盖价值：生产代码用的正是 macOS 原生后端（Keychain），本用例是唯一直接验证
//! 该链路的用例（内存后端只能验证 SecretStore 的包装逻辑）。
//!
//! Linux（CI runner）无 secret service 守护进程，故仅在 macOS 编译执行。

#[cfg(target_os = "macos")]
#[test]
fn keyring_secret_roundtrip() -> voucher_core::Result<()> {
    let store = voucher_core::SecretStore::new("VoucherStudioTest");
    // 账号按进程号唯一：两次运行（甚至并行）不会抢同一条目，也从根上避开
    // 「上一轮留下的条目属于另一个构建、本次访问要弹 Keychain 授权」的死锁。
    // 条目仍会被下面的 delete 清干净，不留残渣。
    let account = format!("test_account_{}", std::process::id());
    // 沙箱/无 GUI 会话里 Keychain 不可访问（UNIX[Operation not permitted]）：
    // 这是环境限制而非逻辑缺陷，跳过而不是让 CI 红。
    //
    // 幂等：上一轮若在断言中途失败、或两次测试进程并行，条目会残留；Keychain 的
    // `set` 对已存在条目报 -25299（The specified item already exists），整轮 workspace
    // 就会长红。先删一次再写；`delete` 对「本就不存在」返回 Ok(false)，不是错误。
    if let Err(e) = store.delete(account.as_str()) {
        let msg = e.to_string();
        if msg.contains("Operation not permitted") {
            eprintln!("跳过：当前进程无权访问 Keychain（{msg}）");
            return Ok(());
        }
        return Err(e);
    }
    if let Err(e) = store.set(account.as_str(), "s3cret-value") {
        let msg = e.to_string();
        if msg.contains("Operation not permitted") {
            eprintln!("跳过：当前进程无权访问 Keychain（{msg}）");
            return Ok(());
        }
        return Err(e);
    }
    assert_eq!(
        store.get(account.as_str())?.as_deref(),
        Some("s3cret-value")
    );
    assert!(store.delete(account.as_str())?);
    assert_eq!(store.get(account.as_str())?, None);
    assert!(!store.delete(account.as_str())?);
    Ok(())
}
