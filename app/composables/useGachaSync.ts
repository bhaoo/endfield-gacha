import { invoke } from "@tauri-apps/api/core";
import type { AppConfig, User } from "~/types/gacha";
import type { GachaAuth, SyncResult, SyncStatus } from "~/composables/gacha";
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

  const resolveStopSeqId = async (
    targetUid: string,
    type: "char" | "weapon",
    full?: boolean,
  ) => {
    if (full) return "";
    const metaSeqId = await readMaxSeqIdFromMeta(targetUid, type);
    if (metaSeqId) return metaSeqId;
    // 旧数据文件可能未写入 max_seqid，从原始记录计算水位
    return await getGlobalMaxSeqIdFromRaw(targetUid, type);
  };

  const runSyncStep = async (
    label: string,
    runner: () => Promise<SyncResult>,
  ): Promise<SyncResult> => {
    try {
      return await runner();
    } catch (err: any) {
      console.error(`[${label}] 执行异常:`, err);
      return {
        count: 0,
        status: "all_failed",
        failedPools: [label],
        totalPools: 1,
        failureReason: String(err?.message || err || "未知错误"),
        warnings: [],
      };
    }
  };

  const resolveCombinedStatus = (
    charStatus: SyncStatus,
    weaponStatus: SyncStatus,
  ): SyncStatus => {
    if (charStatus === "success" && weaponStatus === "success") return "success";
    if (charStatus === "all_failed" && weaponStatus === "all_failed") {
      return "all_failed";
    }
    return "partial_failed";
  };

  const formatAddedSummary = (charCount: number, weaponCount: number) => {
    if (charCount > 0 && weaponCount > 0) {
      return `新增干员 ${charCount} 条、武器 ${weaponCount} 条记录`;
    }
    if (charCount > 0) {
      return `新增干员 ${charCount} 条记录（武器暂无新增）`;
    }
    if (weaponCount > 0) {
      return `新增武器 ${weaponCount} 条记录（干员暂无新增）`;
    }
    return "";
  };

  const handleSync = async (
    uid: string,
    options?: { full?: boolean },
  ) => {
    if (isSyncing.value) return;
    const actionLabel = options?.full ? "全量同步" : "同步";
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
    syncProgress.value = { type: "char", poolName: "", page: 0 };
    showToast(
      `${actionLabel}开始`,
      options?.full
        ? "将全量获取干员与武器数据（耗时较长），用于补齐近90天内本地缺失的记录。"
        : "正在获取干员与武器数据...",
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

      // 阶段一：同步干员并立即刷新本地干员数据
      const charResult = await runSyncStep("干员同步", async () => {
        const stopSeqId = await resolveStopSeqId(
          effectiveUid,
          "char",
          options?.full,
        );
        return await syncCharacters(
          effectiveUid,
          auth.u8Token,
          auth.provider,
          auth.serverId,
          { stopSeqId },
        );
      });
      await loadUserData(effectiveUid, "char");

      // 阶段二：同步武器并立即刷新本地武器数据
      const weaponResult = await runSyncStep("武器同步", async () => {
        const stopSeqId = await resolveStopSeqId(
          effectiveUid,
          "weapon",
          options?.full,
        );
        return await syncWeapons(
          effectiveUid,
          auth.u8Token,
          auth.provider,
          auth.serverId,
          { stopSeqId },
        );
      });
      await loadUserData(effectiveUid, "weapon");

      const totalCount = charResult.count + weaponResult.count;
      const combinedStatus = resolveCombinedStatus(
        charResult.status,
        weaponResult.status,
      );
      const addedSummary = formatAddedSummary(
        charResult.count,
        weaponResult.count,
      );

      if (totalCount > 0) {
        scheduleAutoSync(effectiveUid, "抽卡记录已保存");
      }

      const failedPoolsParts: string[] = [];
      if (charResult.failedPools.length > 0) {
        failedPoolsParts.push(`干员失败池：${charResult.failedPools.join("、")}`);
      }
      if (weaponResult.failedPools.length > 0) {
        failedPoolsParts.push(`武器失败池：${weaponResult.failedPools.join("、")}`);
      }
      const failedPoolsText = failedPoolsParts.join("；");

      const reasons = Array.from(
        new Set(
          [charResult.failureReason, weaponResult.failureReason].filter(
            (r): r is string => Boolean(r),
          ),
        ),
      );
      const reasonText = reasons.length > 0 ? `；原因：${reasons.join("；")}` : "";

      const warningText = [
        ...(charResult.warnings || []),
        ...(weaponResult.warnings || []),
      ].join(" ");

      if (combinedStatus === "success") {
        if (totalCount > 0) {
          showToast(
            `${actionLabel}成功`,
            [`${addedSummary}！`, warningText].filter(Boolean).join(" "),
          );
        } else {
          showToast(
            `${actionLabel}成功`,
            [
              options?.full
                ? "未发现新增记录。"
                : "干员和武器记录均已是最新啦！如果是刚抽的话可能有延迟哦~",
              warningText,
            ].filter(Boolean).join(" "),
          );
        }
      } else if (combinedStatus === "partial_failed") {
        const baseMsg =
          totalCount > 0
            ? `${addedSummary}，但存在部分同步失败。`
            : "未获取到新增记录，且存在部分同步失败。";
        showToast(
          `${actionLabel}部分失败`,
          [baseMsg, failedPoolsText, reasonText, warningText].filter(Boolean).join(" "),
        );
      } else {
        const failMsg =
          totalCount > 0
            ? `${addedSummary}，但干员与武器均未完整成功。`
            : "干员与武器同步均失败，所有分页在重试 3 次后仍获取失败。";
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
