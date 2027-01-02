//! 对外设备列表：聚合存活登录会话与推送注册，**脱敏**（不含 token）。

use crate::error::Result;
use crate::Platform;

use super::types::DeviceView;

/// 把存活会话与推送注册合成脱敏设备视图（handler 与异步门面共用同一份规则）。
pub(crate) fn device_views_from(
    sessions: &[crate::SessionRow],
    push: &[super::types::DeviceRow],
) -> Vec<DeviceView> {
    let mut views = Vec::new();
    let mut matched_push = std::collections::HashSet::new();

    // 1) 存活登录会话（真正能发起请求的设备）。
    for s in sessions {
        if s.device_id.trim().is_empty() {
            // 老会话（注册时未带 device_id）没有稳定设备标识，仍可通过
            // /api/sessions/{sid}/revoke 按 sid 下线，这里不混入设备列表。
            continue;
        }
        let name = s.device_name.to_lowercase();
        let mut push_enabled = false;
        for d in push {
            let p = d.platform.to_lowercase();
            if !p.is_empty() && !name.is_empty() && name.contains(&p) {
                push_enabled = true;
                matched_push.insert(d.platform.clone());
                break;
            }
        }
        views.push(DeviceView {
            device_id: s.device_id.clone(),
            platform: if s.device_name.trim().is_empty() {
                "unknown".to_string()
            } else {
                s.device_name.clone()
            },
            last_seen: s.last_seen,
            push_enabled,
            current: s.current,
        });
    }

    // 2) 仅有推送注册、没有存活会话的设备（如 token 先于登录注册）。
    for d in push {
        if matched_push.contains(&d.platform) {
            continue;
        }
        views.push(DeviceView {
            device_id: format!("push:{}", d.platform),
            platform: d.platform.clone(),
            last_seen: d.last_seen,
            push_enabled: true,
            current: false,
        });
    }

    views.sort_by_key(|a| std::cmp::Reverse(a.last_seen));
    views
}

impl Platform {
    /// 对外设备列表：聚合存活登录会话与推送注册，**脱敏**（不含 token）。
    pub(crate) async fn device_views(
        &self,
        user_id: &str,
        current_token: &str,
    ) -> Result<Vec<DeviceView>> {
        let sessions = self.sessions_of(user_id, current_token).await?;
        let push = self.devices_of(user_id).await?;
        Ok(device_views_from(&sessions, &push))
    }
}
