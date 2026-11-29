import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import type {
  MetadataCheckUpdateResult,
  MetadataPrefetchProgress,
  MetadataPrefetchResult,
  MetadataSnapshot,
  MetadataSourceConfig,
  MetadataSyncCoreResult,
  MetadataTestSourceResult,
  SourceProbeResult,
} from "~/types/gacha";

const getErrorMessage = (error: unknown, fallback: string) => {
  if (typeof error === "string" && error.trim()) return error.trim();
  if (error instanceof Error && error.message.trim()) return error.message.trim();
  if (error && typeof error === "object") {
    const msg = Reflect.get(error, "message");
    if (typeof msg === "string" && msg.trim()) return msg.trim();
  }
  return fallback;
};

export const normalizeMetadataBaseUrlPreview = (input: string): string => {
  const trimmed = String(input || "").trim();
  if (!trimmed) return "";
  let clean = trimmed.replace(/\/+$/, "");
  if (clean.toLowerCase().endsWith("/manifest.json")) {
    clean = clean.slice(0, -"/manifest.json".length).replace(/\/+$/, "");
  }
  return clean;
};

export const useMetadata = () => {
  const toast = useToast();
  const { isWindows, detect: detectPlatform } = usePlatform();
  const { metadataConfig, saveConfig } = useUserStore();
  const { reloadPoolInfo } = useGachaSync();

  const snapshot = useState<MetadataSnapshot | null>("global-metadata-snapshot", () => null);
  const isChecking = useState<boolean>("global-metadata-checking", () => false);
  const isSyncing = useState<boolean>("global-metadata-syncing", () => false);
  const isProbing = useState<boolean>("global-metadata-probing", () => false);
  const isPrefetching = useState<boolean>("global-metadata-prefetching", () => false);
  const prefetchProgress = useState<MetadataPrefetchProgress | null>(
    "global-metadata-prefetch-progress",
    () => null,
  );
  const startupChecked = useState<boolean>("global-metadata-startup-checked", () => false);
  const failedAssets = useState<Record<string, boolean>>("global-metadata-failed-assets", () => ({}));

  const assetOrigin = computed(() =>
    isWindows.value ? "http://arkdata.localhost" : "arkdata://localhost",
  );

  const buildAssetFailureKey = (kind: "char" | "weapon", id: string, hash: string) =>
    `${kind}:${id}:${hash}`;

  const getCharIconUrl = (charId?: string): string => {
    const id = String(charId || "").trim();
    if (!id) return "";
    const hash = snapshot.value?.charIconHashes?.[id];
    if (!hash) return "";
    if (failedAssets.value[buildAssetFailureKey("char", id, hash)]) return "";
    return `${assetOrigin.value}/character/${encodeURIComponent(id)}?v=${encodeURIComponent(hash)}`;
  };

  const getWeaponIconUrl = (weaponId?: string): string => {
    const id = String(weaponId || "").trim();
    if (!id) return "";
    const hash = snapshot.value?.weaponIconHashes?.[id];
    if (!hash) return "";
    if (failedAssets.value[buildAssetFailureKey("weapon", id, hash)]) return "";
    return `${assetOrigin.value}/weapon/${encodeURIComponent(id)}?v=${encodeURIComponent(hash)}`;
  };

  const markAssetFailed = (kind: "char" | "weapon", rawId?: string) => {
    const id = String(rawId || "").trim();
    if (!id) return;
    const hash =
      kind === "char"
        ? snapshot.value?.charIconHashes?.[id]
        : snapshot.value?.weaponIconHashes?.[id];
    if (!hash) return;
    const key = buildAssetFailureKey(kind, id, hash);
    if (failedAssets.value[key]) return;
    failedAssets.value = {
      ...failedAssets.value,
      [key]: true,
    };
  };

  const resetFailedAssets = () => {
    failedAssets.value = {};
  };

  const loadLocalSnapshot = async (): Promise<MetadataSnapshot | null> => {
    try {
      await detectPlatform();
      const data = await invoke<MetadataSnapshot>("metadata_get_snapshot");
      snapshot.value = data;
      return data;
    } catch (e) {
      console.error("[metadata] metadata_get_snapshot failed", e);
      return null;
    }
  };

  const syncCore = async (): Promise<MetadataSyncCoreResult> => {
    isSyncing.value = true;
    try {
      const result = await invoke<MetadataSyncCoreResult>("metadata_sync_core");
      snapshot.value = result.snapshot;
      resetFailedAssets();
      if (result.poolInfoUpdated) {
        await reloadPoolInfo();
      }
      return result;
    } finally {
      isSyncing.value = false;
    }
  };

  const checkUpdate = async (): Promise<MetadataCheckUpdateResult> => {
    isChecking.value = true;
    try {
      const result = await invoke<MetadataCheckUpdateResult>("metadata_check_update");
      await loadLocalSnapshot();
      return result;
    } finally {
      isChecking.value = false;
    }
  };

  const checkAndSyncOnStartup = async () => {
    if (startupChecked.value) return;
    startupChecked.value = true;

    await loadLocalSnapshot();

    let checkRes: MetadataCheckUpdateResult;
    try {
      checkRes = await checkUpdate();
    } catch (err) {
      console.warn("[metadata] 启动检查元数据更新失败（将使用本地缓存）:", err);
      await loadLocalSnapshot();
      return;
    }

    if (!checkRes.hasUpdate) {
      return;
    }

    const updatingToast = toast.add({
      title: "检测到资源更新",
      description: "正在从远端拉取以更新元数据...",
      icon: "i-lucide-refresh-cw",
      color: "primary",
      duration: 0,
    });

    try {
      const syncRes = await syncCore();
      toast.remove(updatingToast.id);
      const poolDelta = syncRes.poolInfoAdded + syncRes.poolInfoPatched;
      const detailParts = [`版本 ${syncRes.snapshot.packageVersion}`];
      if (poolDelta > 0) detailParts.push(`更新 ${poolDelta} 个卡池`);
      if (syncRes.refreshedImages > 0) detailParts.push(`刷新 ${syncRes.refreshedImages} 张图标`);
      toast.add({
        title: "元数据已更新",
        description: detailParts.join(" · "),
        icon: "i-lucide-badge-check",
        color: "success",
      });
    } catch (err) {
      toast.remove(updatingToast.id);
      await loadLocalSnapshot();
      toast.add({
        title: "元数据更新失败",
        description: getErrorMessage(err, "拉取远端元数据失败，请稍后在设置页重试"),
        icon: "i-lucide-triangle-alert",
        color: "error",
      });
    }
  };

  const manualCheckAndSync = async () => {
    const checkRes = await checkUpdate();
    if (!checkRes.hasUpdate) {
      toast.add({
        title: "元数据已是最新",
        description: `当前版本 ${checkRes.localVersion || checkRes.remoteVersion}`,
        icon: "i-lucide-badge-check",
        color: "success",
      });
      return { updated: false, checkRes };
    }

    const updatingToast = toast.add({
      title: "检测到资源更新",
      description: "正在从远端拉取以更新元数据...",
      icon: "i-lucide-refresh-cw",
      color: "primary",
      duration: 0,
    });

    try {
      const syncRes = await syncCore();
      toast.remove(updatingToast.id);
      toast.add({
        title: "元数据已更新",
        description: `已更新至版本 ${syncRes.snapshot.packageVersion}`,
        icon: "i-lucide-badge-check",
        color: "success",
      });
      return { updated: true, checkRes, syncRes };
    } catch (err) {
      toast.remove(updatingToast.id);
      await loadLocalSnapshot();
      throw err;
    }
  };

  const prefetchIcons = async (): Promise<MetadataPrefetchResult> => {
    if (isPrefetching.value) {
      throw new Error("图标预热任务正在进行中");
    }
    isPrefetching.value = true;
    prefetchProgress.value = {
      completed: 0,
      total: snapshot.value?.cacheStats.totalCount || 0,
      skipped: 0,
      downloaded: 0,
      failed: 0,
      downloadedBytes: 0,
    };

    let unlisten: (() => void) | null = null;
    try {
      unlisten = await listen<MetadataPrefetchProgress>("metadata-prefetch-progress", (event) => {
        prefetchProgress.value = event.payload;
      });
      const result = await invoke<MetadataPrefetchResult>("metadata_prefetch_icons");
      snapshot.value = result.snapshot;
      resetFailedAssets();
      return result;
    } finally {
      if (unlisten) unlisten();
      isPrefetching.value = false;
    }
  };

  const probeAllSources = async (): Promise<SourceProbeResult[]> => {
    isProbing.value = true;
    try {
      const probes = await invoke<SourceProbeResult[]>("metadata_probe_sources");
      await loadLocalSnapshot();
      return probes;
    } finally {
      isProbing.value = false;
    }
  };

  const testSource = async (baseUrl: string): Promise<MetadataTestSourceResult> => {
    return await invoke<MetadataTestSourceResult>("metadata_test_source", {
      baseUrl,
    });
  };

  const clearImageCache = async (): Promise<MetadataSnapshot> => {
    const next = await invoke<MetadataSnapshot>("metadata_clear_image_cache");
    snapshot.value = next;
    resetFailedAssets();
    return next;
  };

  const persistMetadataConfig = async (): Promise<boolean> => {
    const ok = await saveConfig();
    if (ok) {
      await loadLocalSnapshot();
    }
    return ok;
  };

  const upsertCustomSource = async (
    payload: Pick<MetadataSourceConfig, "name" | "baseUrl"> & { id?: string; enabled?: boolean },
  ) => {
    const normalizedBaseUrl = normalizeMetadataBaseUrlPreview(payload.baseUrl);
    if (!normalizedBaseUrl) {
      throw new Error("请输入有效的数据源 Base URL");
    }
    const name = String(payload.name || "").trim() || normalizedBaseUrl;
    const id =
      payload.id?.trim() ||
      `custom-${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 6)}`;

    const list = [...(metadataConfig.value.customSources || [])];
    const idx = list.findIndex((s) => s.id === id);
    const entry: MetadataSourceConfig = {
      id,
      name,
      baseUrl: normalizedBaseUrl,
      enabled: payload.enabled ?? true,
      builtin: false,
    };
    if (idx >= 0) list.splice(idx, 1, entry);
    else list.push(entry);

    metadataConfig.value = {
      ...metadataConfig.value,
      customSources: list,
    };
    await persistMetadataConfig();
    return entry;
  };

  const removeCustomSource = async (id: string) => {
    const list = (metadataConfig.value.customSources || []).filter((s) => s.id !== id);
    const nextSelected =
      metadataConfig.value.selectedSourceId === id
        ? "arkmetadata-github"
        : metadataConfig.value.selectedSourceId;
    metadataConfig.value = {
      ...metadataConfig.value,
      selectedSourceId: nextSelected,
      customSources: list,
    };
    await persistMetadataConfig();
  };

  const setSourceEnabled = async (source: MetadataSourceConfig, enabled: boolean) => {
    if (source.builtin) {
      const disabled = new Set(metadataConfig.value.disabledBuiltinIds || []);
      if (enabled) disabled.delete(source.id);
      else disabled.add(source.id);
      metadataConfig.value = {
        ...metadataConfig.value,
        disabledBuiltinIds: Array.from(disabled),
      };
    } else {
      const list = (metadataConfig.value.customSources || []).map((s) =>
        s.id === source.id ? { ...s, enabled } : s,
      );
      metadataConfig.value = {
        ...metadataConfig.value,
        customSources: list,
      };
    }
    await persistMetadataConfig();
  };

  return {
    snapshot,
    metadataConfig,
    isChecking,
    isSyncing,
    isProbing,
    isPrefetching,
    prefetchProgress,
    getCharIconUrl,
    getWeaponIconUrl,
    markAssetFailed,
    resetFailedAssets,
    loadLocalSnapshot,
    checkUpdate,
    syncCore,
    checkAndSyncOnStartup,
    manualCheckAndSync,
    prefetchIcons,
    probeAllSources,
    testSource,
    clearImageCache,
    persistMetadataConfig,
    upsertCustomSource,
    removeCustomSource,
    setSourceEnabled,
  };
};
