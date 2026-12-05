//! commerce 两个后端（SQLite / PostgreSQL）共用的、与方言无关的纯业务规则。
//!
//! 只放不碰连接与 SQL 的校验/映射，避免 SQLite 与 PG 两份仓储各抄一遍规则，
//! 被质量闸门判为跨文件重复窗口。错误类型统一为端口层 [`CommerceRepoError`]，
//! 两个后端在写库前都必须先过同一道校验，错误文案与判定顺序保持一致。

use wxlike_persistence::CommerceJournalLine;

use super::repo_error::CommerceRepoError;

/// 卡与订单不属于同一商户。
pub(super) fn card_order_mismatch() -> CommerceRepoError {
    CommerceRepoError::business("card and order belong to different merchants")
}

/// 同一张卡已经对该订单核销过。
pub(super) fn card_already_redeemed() -> CommerceRepoError {
    CommerceRepoError::business("card already redeemed for this order")
}

/// 补账分录写库前校验：至少一行、每行金额为正、方向合法、借贷必须平衡。
///
/// 判定顺序与历史两份实现逐字对齐（先空行、再逐行金额/方向、最后平衡），
/// 因此抽取不改变任何既有行为与错误文案。
pub(super) fn validate_journal_lines(
    lines: &[CommerceJournalLine],
) -> Result<(), CommerceRepoError> {
    if lines.is_empty() {
        return Err(CommerceRepoError::business(
            "journal needs at least one line",
        ));
    }
    let mut debit = 0i64;
    let mut credit = 0i64;
    for line in lines {
        if line.amount_cents <= 0 {
            return Err(CommerceRepoError::business(
                "journal amount must be positive",
            ));
        }
        match line.direction.as_str() {
            "debit" => debit += line.amount_cents,
            "credit" => credit += line.amount_cents,
            other => {
                return Err(CommerceRepoError::business(format!(
                    "bad direction {other}"
                )))
            }
        }
    }
    if debit != credit {
        return Err(CommerceRepoError::business("journal entries must balance"));
    }
    Ok(())
}
