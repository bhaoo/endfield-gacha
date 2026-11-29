<template>
  <UCard>
    <template #header>
      <div class="flex items-center justify-between gap-2">
        <div class="flex items-center gap-2">
          <UIcon name="i-lucide-database" class="text-gray-500" />
          <span class="font-semibold">元数据与图片资源</span>
        </div>
      </div>
    </template>

    <div class="space-y-4">
      <p class="text-sm text-gray-600 dark:text-gray-300">
        从元数据源增量同步六星干员/武器图标索引与卡池信息。图片默认按需懒加载并持久化缓存至本地
        <code class="px-1 py-0.5 rounded bg-gray-100 dark:bg-gray-800">userData/metadata/</code>
        ，不参与 WebDAV 同步。
      </p>

      <!-- 状态概览 -->
      <div class="grid grid-cols-1 gap-3 sm:grid-cols-3">
        <div class="rounded-lg border border-default p-3">
          <p class="text-xs text-muted">当前元数据版本</p>
          <p class="mt-1 truncate text-sm font-semibold tabular-nums">
            {{ snapshot?.hasLocalManifest ? snapshot.packageVersion : "尚未同步" }}
          </p>
          <p class="mt-0.5 truncate text-xs text-muted">
            {{ snapshot?.lastSyncedAt ? `同步于 ${formatDateTime(snapshot.lastSyncedAt)}` : "暂无本地缓存" }}
          </p>
        </div>

        <div class="rounded-lg border border-default p-3">
          <p class="text-xs text-muted">当前活跃数据源</p>
          <p class="mt-1 truncate text-sm font-semibold">
            {{ snapshot?.activeSourceName || "尚未探测" }}
          </p>
          <p class="mt-0.5 truncate text-xs text-muted">
            {{ snapshot?.lastCheckedAt ? `检查于 ${formatDateTime(snapshot.lastCheckedAt)}` : "启动时自动检查" }}
          </p>
        </div>

        <div class="rounded-lg border border-default p-3">
          <p class="text-xs text-muted">六星图标本地缓存</p>
          <p class="mt-1 truncate text-sm font-semibold tabular-nums">
            {{ cacheStats.cachedCount }} / {{ cacheStats.totalCount }} 张
          </p>
          <p class="mt-0.5 truncate text-xs text-muted tabular-nums">
            {{ formatBytes(cacheStats.cachedBytes) }} / {{ formatBytes(cacheStats.totalBytes) }}
          </p>
        </div>
      </div>

      <!-- 调度策略 -->
      <div class="flex flex-wrap items-center justify-between gap-3 rounded-lg border border-default p-3">
        <div class="min-w-0">
          <p class="text-sm font-medium">多源调度模式</p>
          <p class="text-xs text-muted">
            自动模式并发竞速选择最快可用源，单源异常时自动故障转移；手动模式优先使用你指定的源。
          </p>
        </div>
        <USelect
          :model-value="metadataConfig.mode"
          :items="modeOptions"
          size="sm"
          class="w-48 shrink-0"
          @update:model-value="onModeChange"
        />
      </div>

      <!-- 预热进度 -->
      <div
        v-if="isPrefetching && prefetchProgress"
        class="space-y-1.5 rounded-lg border border-primary/30 bg-primary/5 p-3"
      >
        <div class="flex items-center justify-between text-xs">
          <span class="font-medium">正在预热全部六星图标...</span>
          <span class="tabular-nums text-muted">
            {{ prefetchProgress.completed }} / {{ prefetchProgress.total }}（新增 {{ prefetchProgress.downloaded }} · 跳过 {{ prefetchProgress.skipped }} · 失败 {{ prefetchProgress.failed }}）
          </span>
        </div>
        <UProgress
          :model-value="prefetchProgress.completed"
          :max="prefetchProgress.total || 1"
          size="sm"
        />
      </div>

      <!-- 异常告警 -->
      <UAlert
        v-if="snapshot?.lastError"
        color="warning"
        variant="subtle"
        icon="i-lucide-triangle-alert"
        title="最近一次元数据检查存在异常"
        :description="snapshot.lastError"
      />

      <!-- 快捷操作 -->
      <div class="flex flex-wrap gap-2">
        <UButton
          icon="i-lucide-refresh-cw"
          color="primary"
          :loading="isChecking || isSyncing"
          :disabled="isPrefetching"
          @click="onCheckAndSync"
        >
          检查并更新
        </UButton>

        <UButton
          icon="i-lucide-download"
          color="neutral"
          variant="outline"
          :loading="isPrefetching"
          :disabled="isChecking || isSyncing"
          @click="onPrefetchAll"
        >
          预热全部六星图标
        </UButton>

        <UButton
          icon="i-lucide-activity"
          color="neutral"
          variant="outline"
          :loading="isProbing"
          @click="onProbeAll"
        >
          测速全部源
        </UButton>

        <UButton
          icon="i-lucide-trash-2"
          color="neutral"
          variant="outline"
          :disabled="cacheStats.cachedCount === 0 || isPrefetching || isClearingCache"
          @click="isClearConfirmOpen = true"
        >
          清理图片缓存
        </UButton>
      </div>

      <!-- 元数据源列表 -->
      <div class="space-y-2">
        <div class="flex items-center justify-between gap-2">
          <p class="text-sm font-medium">元数据源列表</p>
          <UButton
            icon="i-lucide-plus"
            size="xs"
            color="neutral"
            variant="outline"
            @click="openCreateSourceModal"
          >
            添加自定义源
          </UButton>
        </div>

        <div class="divide-y divide-default overflow-hidden rounded-lg border border-default">
          <div
            v-for="source in allSources"
            :key="source.id"
            class="flex flex-wrap items-center justify-between gap-3 p-3"
          >
            <div class="min-w-0 flex-1 space-y-0.5">
              <div class="flex flex-wrap items-center gap-1.5">
                <span class="text-sm font-medium">{{ source.name }}</span>
                <UBadge v-if="source.builtin" color="neutral" variant="subtle" size="xs">
                  内置
                </UBadge>
                <UBadge
                  v-if="snapshot?.activeSourceId === source.id"
                  color="primary"
                  variant="subtle"
                  size="xs"
                >
                  当前活跃
                </UBadge>
                <UBadge
                  v-if="metadataConfig.mode === 'manual' && metadataConfig.selectedSourceId === source.id"
                  color="success"
                  variant="subtle"
                  size="xs"
                >
                  手动首选
                </UBadge>
              </div>
              <p class="break-all text-xs text-muted">{{ source.baseUrl }}</p>
            </div>

            <div class="flex shrink-0 items-center gap-2">
              <template v-if="probeById[source.id]">
                <UBadge
                  v-if="probeById[source.id]?.ok"
                  color="success"
                  variant="subtle"
                  size="xs"
                  class="tabular-nums"
                >
                  {{ probeById[source.id]?.latencyMs ?? 0 }} ms
                </UBadge>
                <UTooltip v-else :text="probeById[source.id]?.error || '不可用'">
                  <UBadge color="error" variant="subtle" size="xs">
                    不可用
                  </UBadge>
                </UTooltip>
              </template>

              <UButton
                v-if="metadataConfig.mode === 'manual' && metadataConfig.selectedSourceId !== source.id"
                size="xs"
                color="neutral"
                variant="outline"
                :disabled="!source.enabled"
                @click="onSelectManualSource(source.id)"
              >
                设为首选
              </UButton>

              <USwitch
                :model-value="source.enabled"
                size="sm"
                @update:model-value="(val) => onToggleSource(source, Boolean(val))"
              />

              <template v-if="!source.builtin">
                <UButton
                  icon="i-lucide-pencil"
                  size="xs"
                  color="neutral"
                  variant="ghost"
                  @click="openEditSourceModal(source)"
                />
                <UButton
                  icon="i-lucide-trash-2"
                  size="xs"
                  color="error"
                  variant="ghost"
                  @click="onRemoveCustomSource(source)"
                />
              </template>
            </div>
          </div>
        </div>
      </div>
    </div>

    <!-- 添加/编辑自定义源弹窗 -->
    <UModal
      v-model:open="isSourceModalOpen"
      :title="editingSourceId ? '编辑自定义元数据源' : '添加自定义元数据源'"
    >
      <template #body>
        <div class="space-y-3">
          <div class="space-y-1">
            <p class="text-xs text-muted">名称</p>
            <UInput
              v-model="sourceForm.name"
              placeholder="例如：自建 S3 镜像 / Git 仓库"
              class="w-full"
            />
          </div>

          <div class="space-y-1">
            <p class="text-xs text-muted">静态根目录 Base URL</p>
            <UInput
              v-model="sourceForm.baseUrl"
              placeholder="https://cdn.example.com/arkmetadata"
              class="w-full"
            />
            <p v-if="previewManifestUrl" class="break-all text-xs text-muted">
              最终将请求：<code class="rounded bg-elevated px-1 py-0.5">{{ previewManifestUrl }}</code>
            </p>
          </div>

          <UAlert
            v-if="sourceTestResult"
            :color="sourceTestResult.ok ? 'success' : 'error'"
            variant="subtle"
            :icon="sourceTestResult.ok ? 'i-lucide-badge-check' : 'i-lucide-triangle-alert'"
            :title="sourceTestResult.ok ? '连通性测试通过' : '连通性测试失败'"
            :description="
              sourceTestResult.ok
                ? `延迟 ${sourceTestResult.latencyMs ?? 0} ms · 版本 ${sourceTestResult.packageVersion || '-'} · 共 ${sourceTestResult.fileCount ?? 0} 个文件`
                : sourceTestResult.error || '无法读取合法的 ManifestV2'
            "
          />
        </div>
      </template>

      <template #footer>
        <div class="flex w-full items-center justify-between gap-2">
          <UButton
            icon="i-lucide-plug-zap"
            color="neutral"
            variant="outline"
            :loading="isTestingSource"
            :disabled="!sourceForm.baseUrl.trim()"
            @click="onTestSourceForm"
          >
            连通性测试
          </UButton>

          <div class="flex items-center gap-2">
            <UButton
              color="neutral"
              variant="ghost"
              @click="isSourceModalOpen = false"
            >
              取消
            </UButton>
            <UButton
              color="primary"
              :loading="isSavingSource"
              :disabled="!sourceForm.baseUrl.trim()"
              @click="onSaveSourceForm"
            >
              保存
            </UButton>
          </div>
        </div>
      </template>
    </UModal>

    <!-- 清理缓存确认弹窗 -->
    <UModal v-model:open="isClearConfirmOpen" title="清理本地图片缓存">
      <template #body>
        <p class="text-sm text-gray-600 dark:text-gray-300">
          将清空已缓存的 {{ cacheStats.cachedCount }} 张六星干员与武器图片（共 {{ formatBytes(cacheStats.cachedBytes) }}），保留核心元数据索引与卡池配置。后续浏览页面时将按需重新拉取。
        </p>
      </template>

      <template #footer>
        <div class="flex w-full justify-end gap-2">
          <UButton
            color="neutral"
            variant="ghost"
            :disabled="isClearingCache"
            @click="isClearConfirmOpen = false"
          >
            取消
          </UButton>
          <UButton
            color="error"
            :loading="isClearingCache"
            @click="onConfirmClearCache"
          >
            确认清理
          </UButton>
        </div>
      </template>
    </UModal>
  </UCard>
</template>

<script setup lang="ts">
import type {
  MetadataSourceConfig,
  MetadataTestSourceResult,
  SourceProbeResult,
} from "~/types/gacha";
import { normalizeMetadataBaseUrlPreview } from "~/composables/useMetadata";

const toast = useToast();
const {
  snapshot,
  metadataConfig,
  isChecking,
  isSyncing,
  isProbing,
  isPrefetching,
  prefetchProgress,
  loadLocalSnapshot,
  manualCheckAndSync,
  prefetchIcons,
  probeAllSources,
  testSource,
  clearImageCache,
  persistMetadataConfig,
  upsertCustomSource,
  removeCustomSource,
  setSourceEnabled,
} = useMetadata();

const modeOptions = [
  { label: "自动测速与故障转移", value: "auto" },
  { label: "手动指定优先源", value: "manual" },
];

const isSourceModalOpen = ref(false);
const editingSourceId = ref<string | null>(null);
const sourceForm = reactive({
  name: "",
  baseUrl: "",
});
const isTestingSource = ref(false);
const isSavingSource = ref(false);
const sourceTestResult = ref<MetadataTestSourceResult | null>(null);

const isClearConfirmOpen = ref(false);
const isClearingCache = ref(false);

onMounted(() => {
  loadLocalSnapshot().catch(console.error);
});

const allSources = computed<MetadataSourceConfig[]>(() => snapshot.value?.sources || []);

const cacheStats = computed(
  () =>
    snapshot.value?.cacheStats || {
      cachedCount: 0,
      totalCount: 0,
      cachedBytes: 0,
      totalBytes: 0,
    },
);

const probeById = computed<Record<string, SourceProbeResult>>(() => {
  const map: Record<string, SourceProbeResult> = {};
  for (const item of snapshot.value?.sourceProbes || []) {
    map[item.id] = item;
  }
  return map;
});

const previewManifestUrl = computed(() => {
  const normalized = normalizeMetadataBaseUrlPreview(sourceForm.baseUrl);
  return normalized ? `${normalized}/manifest.json` : "";
});

watch(
  () => sourceForm.baseUrl,
  () => {
    sourceTestResult.value = null;
  },
);

const getErrorMessage = (error: unknown, fallback: string) => {
  if (typeof error === "string" && error.trim()) return error.trim();
  if (error instanceof Error && error.message.trim()) return error.message.trim();
  return fallback;
};

const formatBytes = (bytes: number) => {
  if (!Number.isFinite(bytes) || bytes <= 0) return "0 B";
  const units = ["B", "KB", "MB", "GB"];
  let value = bytes;
  let unitIdx = 0;
  while (value >= 1024 && unitIdx < units.length - 1) {
    value /= 1024;
    unitIdx++;
  }
  return `${value >= 100 || unitIdx === 0 ? value.toFixed(0) : value.toFixed(1)} ${units[unitIdx]}`;
};

const formatDateTime = (value: string) => {
  const raw = String(value || "").trim();
  if (!raw) return "暂无记录";
  const date = new Date(raw);
  if (Number.isNaN(date.getTime())) return raw;
  return date.toLocaleString("zh-CN", { hour12: false });
};

const onModeChange = async (value: string) => {
  const nextMode = value === "manual" ? "manual" : "auto";
  if (metadataConfig.value.mode === nextMode) return;
  metadataConfig.value = {
    ...metadataConfig.value,
    mode: nextMode,
  };
  await persistMetadataConfig();
};

const onSelectManualSource = async (id: string) => {
  metadataConfig.value = {
    ...metadataConfig.value,
    selectedSourceId: id,
  };
  await persistMetadataConfig();
  toast.add({
    title: "已切换首选数据源",
    color: "success",
  });
};

const onToggleSource = async (source: MetadataSourceConfig, enabled: boolean) => {
  if (!enabled) {
    const enabledCount = allSources.value.filter((s) => s.enabled).length;
    if (enabledCount <= 1) {
      toast.add({
        title: "无法禁用",
        description: "至少需要保留一个启用的元数据源",
        color: "warning",
      });
      return;
    }
  }
  await setSourceEnabled(source, enabled);
};

const onCheckAndSync = async () => {
  try {
    await manualCheckAndSync();
  } catch (err) {
    toast.add({
      title: "检查或更新失败",
      description: getErrorMessage(err, "无法拉取远端元数据"),
      color: "error",
    });
  }
};

const onPrefetchAll = async () => {
  try {
    const res = await prefetchIcons();
    toast.add({
      title: res.failed > 0 ? "预热部分完成" : "六星图标预热完成",
      description: `共 ${res.total} 张：新增下载 ${res.downloaded} 张（${formatBytes(res.downloadedBytes)}），已命中 ${res.skipped} 张${res.failed > 0 ? `，失败 ${res.failed} 张` : ""}`,
      color: res.failed > 0 ? "warning" : "success",
    });
  } catch (err) {
    toast.add({
      title: "图标预热失败",
      description: getErrorMessage(err, "预热六星图标失败"),
      color: "error",
    });
  }
};

const onProbeAll = async () => {
  try {
    const probes = await probeAllSources();
    const okCount = probes.filter((p) => p.ok).length;
    toast.add({
      title: "测速完成",
      description: `${okCount} / ${probes.length} 个数据源可用`,
      color: okCount > 0 ? "success" : "error",
    });
  } catch (err) {
    toast.add({
      title: "测速失败",
      description: getErrorMessage(err, "元数据源测速失败"),
      color: "error",
    });
  }
};

const openCreateSourceModal = () => {
  editingSourceId.value = null;
  sourceForm.name = "";
  sourceForm.baseUrl = "";
  sourceTestResult.value = null;
  isSourceModalOpen.value = true;
};

const openEditSourceModal = (source: MetadataSourceConfig) => {
  editingSourceId.value = source.id;
  sourceForm.name = source.name;
  sourceForm.baseUrl = source.baseUrl;
  sourceTestResult.value = null;
  isSourceModalOpen.value = true;
};

const onTestSourceForm = async () => {
  isTestingSource.value = true;
  try {
    sourceTestResult.value = await testSource(sourceForm.baseUrl);
  } catch (err) {
    sourceTestResult.value = {
      ok: false,
      normalizedBaseUrl: normalizeMetadataBaseUrlPreview(sourceForm.baseUrl),
      manifestUrl: previewManifestUrl.value,
      latencyMs: null,
      packageVersion: null,
      fileCount: null,
      error: getErrorMessage(err, "连通性测试失败"),
    };
  } finally {
    isTestingSource.value = false;
  }
};

const onSaveSourceForm = async () => {
  isSavingSource.value = true;
  try {
    const normalized = normalizeMetadataBaseUrlPreview(sourceForm.baseUrl);
    if (!/^https?:\/\/.+/i.test(normalized)) {
      throw new Error("Base URL 必须以 http:// 或 https:// 开头");
    }
    await upsertCustomSource({
      id: editingSourceId.value || undefined,
      name: sourceForm.name,
      baseUrl: normalized,
      enabled: true,
    });
    isSourceModalOpen.value = false;
    toast.add({
      title: editingSourceId.value ? "数据源已更新" : "已添加自定义数据源",
      color: "success",
    });
  } catch (err) {
    toast.add({
      title: "保存失败",
      description: getErrorMessage(err, "无法保存自定义数据源"),
      color: "error",
    });
  } finally {
    isSavingSource.value = false;
  }
};

const onRemoveCustomSource = async (source: MetadataSourceConfig) => {
  await removeCustomSource(source.id);
  toast.add({
    title: "已删除自定义数据源",
    description: source.name,
    color: "success",
  });
};

const onConfirmClearCache = async () => {
  isClearingCache.value = true;
  try {
    await clearImageCache();
    isClearConfirmOpen.value = false;
    toast.add({
      title: "图片缓存已清理",
      description: "后续浏览角色/武器页时将按需重新拉取",
      color: "success",
    });
  } catch (err) {
    toast.add({
      title: "清理缓存失败",
      description: getErrorMessage(err, "无法清理图片缓存"),
      color: "error",
    });
  } finally {
    isClearingCache.value = false;
  }
};
</script>
