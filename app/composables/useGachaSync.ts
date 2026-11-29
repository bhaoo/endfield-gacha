import { invoke } from "@tauri-apps/api/core";
import type { AppConfig, User } from "~/types/gacha";
import type { GachaAuth } from "~/composables/gacha";
import {
  isSystemUid,
  systemUidLabel,
  SYSTEM_UID_AUTO,
  SYSTEM_UID_BILIBILI,
  SYSTEM_UID_CN,
  SYSTEM_UID_GLOBAL,
  SYSTEM_UID_OFFICIAL,
} from "~/utils/systemAccount";

export const useGachaSync = () => {
  const toast = useToast();
  const isSyncing = useState("gacha-is-syncing", () => false);
  const { isWindows, detect: detectPlatform } = usePlatform();
  const { addUser } = useUserStore();
  const { scheduleAutoSync } = useWebDav();

  type SyncProgress = {
    type: "char" | "weapon" | null;
    poolName: string;
    page: number;
  };

  const syncProgress = useState<SyncProgress>("gacha-sync-progress", () => ({
    type: null,
    poolName: "",
    page: 0,
  }));

  const user_agent = ref(
    "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/125.0.6422.112 Safari/537.36",
  );
  const activeSyncActionLabel = ref("同步");

  const currentUid = useState<string>("current-uid", () => "none");

  const showToast = (title: string, desc: string) => {
    toast.add({
      title: title,
      description: desc,
    });
  };

  const extractRoleIdFromUserKey = (userKey: string) => {
    const sepIndex = userKey.indexOf("_");
    if (sepIndex < 0 || sepIndex >= userKey.length - 1) return "";
    return userKey.slice(sepIndex + 1).trim();
  };

  const {
    poolInfo,
    poolInfoById,
    loadPoolInfo,
    reloadPoolInfo,
    ensureCharPoolInfoForPoolIds,
    ensureWeaponPoolInfoForPoolId,
  } =
    useGachaPoolInfo({ userAgent: user_agent });

  const {
    charRecords,
    weaponRecords,
    charRerunInfo,
    weaponRerunInfo,
    loadUserData,
    saveUserData,
    saveRerunCounts,
    readMaxSeqIdFromMeta,
    getGlobalMaxSeqIdFromRaw,
  } = useGachaRecords({ loadPoolInfo, currentUid });

  const {
    getAuthToken,
    getSystemAuthFromLog,
    findConfigUserByKey,
    initUserRecord,
    upsertLogUser,
    systemRegionLabel,
  } = useGachaAuth({
    userAgent: user_agent,
    isWindows,
    detectPlatform,
    loadPoolInfo,
    addUser,
  });

  const { syncCharacters, syncWeapons } = createGachaApi({
    userAgent: user_agent,
    syncProgress,
    onPageRetryExhausted: ({ type, poolName, page, reason }) => {
      const poolTypeLabel = type === "char" ? "角色池" : "武器池";
      const reasonText = reason ? ` 原因：${reason}` : "";
      showToast(
        `${activeSyncActionLabel.value}中出现分页失败`,
        `${poolTypeLabel}「${poolName}」第 ${page} 页重试 3 次后仍失败。${reasonText}`,
      );
    },
    ensureCharPoolInfoForPoolIds,
    ensureWeaponPoolInfoForPoolId,
    saveUserData,
    saveRerunCounts,
  });

  const { charStatistics, weaponStatistics } = useGachaStatistics({
    charRecords,
    weaponRecords,
    poolInfoById,
    poolInfo,
    charRerunInfo,
    weaponRerunInfo,
  });

  const handleSync = async (
    uid: string,
    type: "char" | "weapon" = "char",
    options?: { full?: boolean },
  ) => {
    if (isSyncing.value) return;
    const actionLabel = options?.full ? "全量备份" : "同步";
    activeSyncActionLabel.value = actionLabel;
    if (!uid || uid === "none") {
      showToast(`${actionLabel}失败`, "请先选择一个账号");
      return;
    }

    await detectPlatform();
    await loadPoolInfo();
    let logSystemUid: string | null = null;
    let selectedLogUser: User | null = null;
    if (isSystemUid(uid) && !isWindows.value) {
      showToast(
        `${actionLabel}失败`,
        "system 账号仅支持 Windows。请通过“添加账号”方式登录后同步。",
      );
      return;
    }

    // 日志识别账号不支持直接同步（无 token）
    if (!isSystemUid(uid)) {
      const config = await invoke<AppConfig>("read_config");
      const existing = findConfigUserByKey(config, uid);
      if (existing?.source === "remote" && !existing.token) {
        showToast(
          `${actionLabel}失败`,
          "该账号来自 WebDAV 恢复，未保存登录状态。请重新登录后再同步最新数据。",
        );
        return;
      }
      if (existing?.source === "login" && !existing.token) {
        showToast(
          `${actionLabel}失败`,
          "该账号缺少 Token。请通过“添加账号”重新登录后同步。",
        );
        return;
      }
      if (
        existing &&
        (existing.source === "log" || (!existing.source && !existing.token))
      ) {
        const provider =
          existing.provider === "gryphline" ? "gryphline" : "hypergryph";
        logSystemUid =
          provider === "gryphline" ? SYSTEM_UID_GLOBAL : SYSTEM_UID_CN;
        selectedLogUser = existing;
      }
    }

    if (logSystemUid && !isWindows.value) {
      showToast(
        `${actionLabel}失败`,
        "system 账号仅支持 Windows。请通过“添加账号”方式登录后同步。",
      );
      return;
    }
    const systemSyncUid = isSystemUid(uid) ? uid : logSystemUid;

    isSyncing.value = true;
    syncProgress.value = { type, poolName: "", page: 0 };
    showToast(
      `${actionLabel}开始`,
      options?.full
        ? `将全量获取${type === "char" ? "干员" : "武器"}数据（耗时较长），用于补齐近90天内的本地缺失的记录。`
        : `正在获取${type === "char" ? "干员" : "武器"}数据...`,
    );

    try {
      let effectiveUid = uid;
      let auth: GachaAuth | null = null;

      if (systemSyncUid) {
        const systemAuth = await getSystemAuthFromLog(systemSyncUid);

        if (selectedLogUser) {
          const expectedNickName = String(
            selectedLogUser.roleId?.nickName || "",
          ).trim();
          const expectedUid = String(selectedLogUser.uid || "").trim();
          const expectedRoleId =
            String(selectedLogUser.roleId?.roleId || "").trim() ||
            extractRoleIdFromUserKey(uid);
          const detectedNickName = String(systemAuth.roleName || "").trim();
          const detectedUid = String(systemAuth.detectedUid || "").trim();
          const detectedRoleId = String(systemAuth.detectedRoleId || "").trim();

          const isUidMatched = expectedUid !== "" && expectedUid === detectedUid;
          const isRoleMatched =
            expectedRoleId !== "" && expectedRoleId === detectedRoleId;

          if (!isUidMatched || !isRoleMatched) {
            const expectedDisplay = `${expectedNickName || "unknown"}(${expectedRoleId || "unknown"})`;
            const detectedDisplay = `${detectedNickName || "unknown"}(${detectedRoleId || "unknown"})`;
            showToast(
              `无法${actionLabel}`,
              `当前账号 ${expectedDisplay} 与当前日志中的账号 ${detectedDisplay} 不一致，请在游戏中打开寻访记录后重试。`,
            );
            return;
          }
        }
        if (!selectedLogUser) {
          const config = await invoke<AppConfig>("read_config");
          const existing = findConfigUserByKey(
            config,
            systemAuth.detectedUserKey,
          );
          if (!existing) {
            await upsertLogUser(systemAuth);
          } else {
            await initUserRecord(systemAuth.detectedUserKey);
          }

          effectiveUid = systemAuth.detectedUserKey;
          currentUid.value = effectiveUid;
        } else {
          effectiveUid = uid;
          currentUid.value = uid;
        }

        const isMainSystemUid =
          systemSyncUid === SYSTEM_UID_CN || systemSyncUid === SYSTEM_UID_GLOBAL;
        const isLegacySystemUid =
          systemSyncUid === SYSTEM_UID_AUTO ||
          systemSyncUid === SYSTEM_UID_OFFICIAL ||
          systemSyncUid === SYSTEM_UID_BILIBILI;

        const regionLabel = systemRegionLabel(systemAuth);

        if (selectedLogUser) {
          showToast(
            "日志账号校验通过",
            `开始同步！`,
          );
        } else if (isMainSystemUid) {
          const extra =
            systemAuth.provider === "hypergryph"
              ? systemAuth.channelLabel
              : systemAuth.serverName || "Global";
          showToast(
            "已识别日志",
            `已切换为 [${extra}] ${systemAuth.roleName || systemAuth.detectedRoleId}(${systemAuth.detectedRoleId})`,
          );
        } else if (isLegacySystemUid) {
          showToast(
            "system 入口已调整",
            `当前选择的是 ${systemUidLabel(systemSyncUid)}，本次将按 ${regionLabel} 方式同步`,
          );
        }

        auth = systemAuth;
      } else {
        auth = await getAuthToken(uid);
      }
      if (!auth) throw new Error("Token 获取失败，请重新登录");

      const useWatermark = !options?.full;
      let stopSeqId = useWatermark
        ? await readMaxSeqIdFromMeta(effectiveUid, type)
        : "";
      if (useWatermark && !stopSeqId) {
        // fallback: 旧数据文件可能未写入 max_seqid
        stopSeqId = await getGlobalMaxSeqIdFromRaw(effectiveUid, type);
      }

      const syncResult =
        type === "char"
          ? await syncCharacters(
              effectiveUid,
              auth.u8Token,
              auth.provider,
              auth.serverId,
              { stopSeqId },
            )
          : await syncWeapons(
              effectiveUid,
              auth.u8Token,
              auth.provider,
              auth.serverId,
              { stopSeqId },
            );

      await loadUserData(effectiveUid, type);

      const failedPoolsText = syncResult.failedPools.length
        ? `失败池：${syncResult.failedPools.join("、")}`
        : "";
      const reasonText = syncResult.failureReason
        ? `；原因：${syncResult.failureReason}`
        : "";
      const warningText = (syncResult.warnings || []).join(" ");

      if (syncResult.status === "success") {
        if (syncResult.count > 0) {
          showToast(
            `${actionLabel}成功`,
            [`新增 ${syncResult.count} 条寻访记录！`, warningText].filter(Boolean).join(" "),
          );
          scheduleAutoSync(effectiveUid, "抽卡记录已保存");
        } else {
          showToast(
            `${actionLabel}成功`,
            [
              options?.full
                ? "未发现新增记录。"
                : "已经是最新的啦！如果是刚抽的话可能有延迟哦~",
              warningText,
            ].filter(Boolean).join(" "),
          );
        }
      } else if (syncResult.status === "partial_failed") {
        const baseMsg =
          syncResult.count > 0
            ? `新增 ${syncResult.count} 条记录，但存在部分分页获取失败。`
            : "未获取到新增记录哦，且存在部分分页获取失败。";
        if (syncResult.count > 0) {
          scheduleAutoSync(effectiveUid, "抽卡记录已保存");
        }
        showToast(
          `${actionLabel}部分失败`,
          [baseMsg, failedPoolsText, reasonText, warningText].filter(Boolean).join(" "),
        );
      } else {
        const failMsg =
          syncResult.count > 0
            ? `新增 ${syncResult.count} 条记录，但所有池都未完整成功。`
            : "所有分页在重试 3 次后仍获取失败。";
        if (syncResult.count > 0) {
          scheduleAutoSync(effectiveUid, "抽卡记录已保存");
        }
        showToast(
          `${actionLabel}全部失败`,
          [failMsg, failedPoolsText, reasonText, warningText].filter(Boolean).join(" "),
        );
      }
    } catch (err: any) {
      showToast(`${actionLabel}失败`, err.message || "未知错误");
      console.error(err);
    } finally {
      isSyncing.value = false;
      syncProgress.value = { type: null, poolName: "", page: 0 };
      activeSyncActionLabel.value = "同步";
    }
  };

  return {
    charRecords,
    weaponRecords,
    charStatistics,
    weaponStatistics,
    poolInfoById,
    reloadPoolInfo,
    charRerunInfo,
    weaponRerunInfo,
    isSyncing,
    syncProgress,
    handleSync,
    loadCharData: (uid: string) => loadUserData(uid, "char"),
    loadWeaponData: (uid: string) => loadUserData(uid, "weapon"),
  };
};
