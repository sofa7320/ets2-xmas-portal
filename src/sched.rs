//! 单写者调度：单消费者命令队列，只在游戏线程 `frame_start` 里 `pump`。
//!
//! 不变量：同一时刻只有一个命令在执行（`active == 1`）；上一个命令的结果收下后
//! 才取下一个。`max_active` 记录运行期观察到的最大并发，应恒 ≤ 1。

use std::collections::VecDeque;

/// 一条待执行命令。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    /// 传送请求（uid）。
    Teleport(u64),
}

/// 一条命令的执行结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandResult {
    pub command: Command,
    pub ok: bool,
    pub detail: String,
}

/// 并发上限被突破的拒绝记录。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConcurrencyRejection {
    /// 实际请求的并发数。
    pub actual: usize,
    /// 允许的上限。
    pub max: usize,
}

impl ConcurrencyRejection {
    /// 错误码：`SubAgentConcurrencyExceeded`。
    pub const CODE: &'static str = "SubAgentConcurrencyExceeded";

    /// 供 `event=plugin` 日志用的明细。
    pub fn log_detail(&self) -> String {
        format!(
            "plugin={} reason={} actual_concurrency={} max_parallel={} result=rejected",
            crate::PLUGIN_NAME,
            Self::CODE,
            self.actual,
            self.max
        )
    }
}

/// 波次准入：若一批请求的并发数超过上限（`max_parallel`，需求 6 规定为 1），
/// 拒绝该批并返回 [`ConcurrencyRejection`]（带实际并发数），不静默降级。
pub fn admit_wave(requested_concurrency: usize, max_parallel: usize) -> Result<(), ConcurrencyRejection> {
    if requested_concurrency > max_parallel {
        Err(ConcurrencyRejection {
            actual: requested_concurrency,
            max: max_parallel,
        })
    } else {
        Ok(())
    }
}

/// 从 `exec/context.json` 读出的执行上下文关键字段。
#[derive(Debug, Clone, serde::Deserialize)]
pub struct ExecContext {
    pub max_parallel: usize,
    #[serde(default)]
    pub target_platform: String,
    #[serde(default)]
    pub execution_platform: String,
}

/// 读取并核对执行上下文：`max_parallel` 必须为 1，否则返回错误（停止波次）。
///
/// 每个执行波次开始前调用；不等于 1 即停，不静默继续。
pub fn load_and_verify_exec_context(
    path: &std::path::Path,
) -> Result<ExecContext, ConcurrencyRejection> {
    let raw = std::fs::read(path).map_err(|_| ConcurrencyRejection {
        actual: 0,
        max: 1,
    })?;
    let context: ExecContext = serde_json::from_slice(&raw).map_err(|_| ConcurrencyRejection {
        actual: 0,
        max: 1,
    })?;
    admit_wave(context.max_parallel, 1)?;
    Ok(context)
}

/// 单消费者调度器。
#[derive(Debug, Default)]
pub struct Scheduler {
    queue: VecDeque<Command>,
    active: usize,
    max_active: usize,
    results: Vec<CommandResult>,
}

impl Scheduler {
    pub fn new() -> Self {
        Self::default()
    }

    /// 入队一条命令（跨线程可入队，但执行只在 pump 里）。
    pub fn submit(&mut self, command: Command) {
        self.queue.push_back(command);
    }

    /// 队列里待执行命令数。
    pub fn pending(&self) -> usize {
        self.queue.len()
    }

    /// 当前活跃执行者数（应为 0 或 1）。
    pub fn active(&self) -> usize {
        self.active
    }

    /// 运行期观察到的最大并发（应 ≤ 1）。
    pub fn max_active(&self) -> usize {
        self.max_active
    }

    /// 已收下的结果。
    pub fn results(&self) -> &[CommandResult] {
        &self.results
    }

    /// 在游戏线程里泵一次：逐条执行队列里的命令，一次只执行一条，
    /// 收下结果后再取下一个。返回本次执行的命令数。
    ///
    /// `exec` 执行单条命令并返回 `(ok, detail)`；它绝不会被并发调用。
    pub fn pump<F>(&mut self, mut exec: F) -> usize
    where
        F: FnMut(&Command) -> (bool, String),
    {
        let mut processed = 0;
        while let Some(command) = self.queue.pop_front() {
            self.active += 1;
            if self.active > self.max_active {
                self.max_active = self.active;
            }
            let (ok, detail) = exec(&command);
            // 先收下结果，再释放活跃位——保证「上一个结果被收下后」才取下一个。
            self.results.push(CommandResult {
                command,
                ok,
                detail,
            });
            self.active -= 1;
            processed += 1;
        }
        processed
    }

    /// 受控波次泵：先做并发准入检查，若 `batch` 的并发请求数超过 `max_parallel`
    /// （需求 6 固定为 1）就**拒绝整批**、不执行任何命令、返回 `SubAgentConcurrencyExceeded`
    /// （带实际并发数），不静默降级为串行。
    pub fn pump_batch<F>(
        &mut self,
        batch: Vec<Command>,
        max_parallel: usize,
        mut exec: F,
    ) -> Result<usize, ConcurrencyRejection>
    where
        F: FnMut(&Command) -> (bool, String),
    {
        admit_wave(batch.len(), max_parallel)?;
        let mut processed = 0;
        for command in batch {
            self.active += 1;
            if self.active > self.max_active {
                self.max_active = self.active;
            }
            let (ok, detail) = exec(&command);
            self.results.push(CommandResult {
                command,
                ok,
                detail,
            });
            self.active -= 1;
            processed += 1;
        }
        Ok(processed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn active_is_never_more_than_one() {
        let mut sched = Scheduler::new();
        for i in 0..50u64 {
            sched.submit(Command::Teleport(i));
        }
        // 执行器在一次调用内自检活跃度：并发计数必须始终为 1。
        let mut concurrent = 0usize;
        let mut peak_concurrent = 0usize;
        sched.pump(|_cmd| {
            concurrent += 1;
            if concurrent > peak_concurrent {
                peak_concurrent = concurrent;
            }
            // 模拟一点工作。
            let sum: u64 = (0..100).sum();
            concurrent -= 1;
            (true, format!("sum={sum}"))
        });
        assert_eq!(peak_concurrent, 1, "executor must never run concurrently");
        assert_eq!(sched.max_active(), 1, "scheduler max_active must be 1");
        assert_eq!(sched.active(), 0, "active must return to 0 after pump");
        assert_eq!(sched.pending(), 0, "all commands consumed");
        assert_eq!(sched.results().len(), 50);
    }

    #[test]
    fn results_are_accepted_in_submission_order() {
        let mut sched = Scheduler::new();
        sched.submit(Command::Teleport(1));
        sched.submit(Command::Teleport(3));
        sched.submit(Command::Teleport(2));
        let mut processed_ids = Vec::new();
        sched.pump(|cmd| {
            processed_ids.push(cmd.clone());
            (true, "ok".to_string())
        });
        assert_eq!(
            processed_ids,
            vec![
                Command::Teleport(1),
                Command::Teleport(3),
                Command::Teleport(2),
            ]
        );
        // 结果与提交顺序一致。
        assert_eq!(sched.results()[0].command, Command::Teleport(1));
        assert_eq!(sched.results()[1].command, Command::Teleport(3));
    }

    #[test]
    fn empty_pump_is_a_noop() {
        let mut sched = Scheduler::new();
        let processed = sched.pump(|_| (true, String::new()));
        assert_eq!(processed, 0);
        assert_eq!(sched.max_active(), 0);
    }

    #[test]
    fn concurrent_batch_is_rejected_with_code_and_actual_count() {
        let mut sched = Scheduler::new();
        let batch = vec![Command::Teleport(1), Command::Teleport(2)];
        // max_parallel=1: 一批 2 个并发请求必须被拒绝，且一个都不执行。
        let result = sched.pump_batch(batch, 1, |_| (true, "ok".to_string()));
        let rejection = result.expect_err("concurrent batch must be rejected");
        assert_eq!(rejection.actual, 2);
        assert_eq!(rejection.max, 1);
        let detail = rejection.log_detail();
        assert!(detail.contains("SubAgentConcurrencyExceeded"), "{detail}");
        assert!(detail.contains("actual_concurrency=2"), "{detail}");
        // 拒绝 = 一个都没跑。
        assert!(sched.results().is_empty(), "rejected batch must not execute");
        assert_eq!(sched.active(), 0);
    }

    #[test]
    fn single_request_batch_is_admitted() {
        let mut sched = Scheduler::new();
        let processed = sched
            .pump_batch(vec![Command::Teleport(1)], 1, |_| (true, "ok".to_string()))
            .expect("single request admitted");
        assert_eq!(processed, 1);
        assert_eq!(sched.max_active(), 1);
    }

    #[test]
    fn admit_wave_boundaries() {
        assert!(admit_wave(0, 1).is_ok());
        assert!(admit_wave(1, 1).is_ok());
        assert_eq!(admit_wave(2, 1).unwrap_err().actual, 2);
        assert_eq!(admit_wave(3, 1).unwrap_err().max, 1);
    }

    #[test]
    fn exec_context_reads_max_parallel_one() {
        // 真实的 exec/context.json 应记录 max_parallel=1；该文件只存在于构建工作区，
        // 由环境变量 `ETS2_TEST_EXEC_CONTEXT` 指定，仓库里不带它。
        let Some(path) = std::env::var_os("ETS2_TEST_EXEC_CONTEXT").map(std::path::PathBuf::from)
        else {
            eprintln!("skip: ETS2_TEST_EXEC_CONTEXT not set");
            return;
        };
        if !path.exists() {
            eprintln!("skip: exec/context.json not present at {}", path.display());
            return;
        }
        let context = load_and_verify_exec_context(&path).expect("context max_parallel must be 1");
        assert_eq!(context.max_parallel, 1);
        assert!(context.target_platform.contains("Windows"), "{}", context.target_platform);
    }

    #[test]
    fn exec_context_with_max_parallel_two_is_rejected() {
        let dir = std::env::temp_dir().join(format!("ets2xp_ctx_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("context.json");
        std::fs::write(&path, br#"{"max_parallel": 2, "target_platform":"x","execution_platform":"y"}"#).unwrap();
        let err = load_and_verify_exec_context(&path).expect_err("max_parallel=2 must be rejected");
        assert_eq!(err.actual, 2);
        let _ = std::fs::remove_dir_all(&dir);
    }

    proptest::proptest! {
        /// 属性 5（单写者部分）：任意命令序列，pump 的 max_active 恒 ≤ 1，
        /// 且处理的命令数等于入队数。
        #[test]
        fn prop_single_writer(cmd_uids in proptest::collection::vec(0u64..1000, 0..60)) {
            let mut sched = Scheduler::new();
            for uid in &cmd_uids {
                sched.submit(Command::Teleport(*uid));
            }
            let n = sched.pump(|_| (true, "ok".to_string()));
            proptest::prop_assert_eq!(n, cmd_uids.len());
            proptest::prop_assert!(sched.max_active() <= 1);
            proptest::prop_assert_eq!(sched.active(), 0);
            proptest::prop_assert_eq!(sched.results().len(), cmd_uids.len());
        }
    }
}
