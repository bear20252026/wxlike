/**
 * 设置页偏好读写 hook（真实态唯一取数姿势）。
 * - 挂载时 getPreferences() 读；读失败由 useSettings().error 暴露，页面显式报错。
 * - update() 走 service.setPreferences：领域层乐观合并，写失败自动回滚快照并抛 ServiceError，
 *   受控开关因订阅快照而自动回退；页面 catch 后 toast 提示。
 */
import { useCallback, useEffect } from "react";
import { useDesktopAppService, useSettings } from "../../service";

export function usePreferences() {
  const svc = useDesktopAppService();
  const state = useSettings();

  useEffect(() => {
    void svc.settings.getPreferences().catch(() => {
      /* 错误已落入 settings 域快照 error，页面按 error 渲染 */
    });
  }, [svc]);

  const update = useCallback(
    (patch: Record<string, unknown>) => svc.settings.setPreferences(patch),
    [svc],
  );

  const reload = useCallback(() => svc.settings.getPreferences(), [svc]);

  return {
    prefs: state.preferences ?? {},
    loading: state.loading,
    error: state.error,
    update,
    reload,
  };
}
