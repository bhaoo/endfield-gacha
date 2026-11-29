<template>
  <UCard>
    <template #header>
      <div class="flex items-center justify-between gap-2">
        <div class="flex items-center gap-2">
          <UIcon name="i-lucide-globe" class="text-gray-500" />
          <span class="font-semibold">网络代理</span>
        </div>
      </div>
    </template>

    <div class="space-y-4">
      <p class="text-sm text-gray-600 dark:text-gray-300">
        网络代理仅作用于下方勾选的模块。
      </p>

      <!-- 代理模式 -->
      <div class="flex flex-wrap items-center justify-between gap-3 rounded-lg border border-default p-3">
        <div class="min-w-0">
          <p class="text-sm font-medium">代理模式</p>
          <p class="text-xs text-muted">{{ modeDescription }}</p>
        </div>
        <USelect
          v-model="proxyConfig.mode"
          :items="modeOptions"
          size="sm"
          class="w-56 shrink-0"
        />
      </div>

      <!-- 自定义代理地址 -->
      <div v-if="proxyConfig.mode === 'custom'" class="space-y-1.5">
        <p class="text-xs text-muted">代理服务器地址（支持 HTTP / HTTPS / SOCKS5）</p>
        <UInput
          v-model="proxyConfig.url"
          placeholder="http://127.0.0.1:7890 或 socks5://127.0.0.1:7890"
          class="w-full"
        />
        <p class="text-xs text-muted">
          支持协议：<code class="rounded bg-elevated px-1 py-0.5">http://</code>、
          <code class="rounded bg-elevated px-1 py-0.5">https://</code>、
          <code class="rounded bg-elevated px-1 py-0.5">socks5://</code>、
          <code class="rounded bg-elevated px-1 py-0.5">socks5h://</code>，如需鉴权可写为
          <code class="rounded bg-elevated px-1 py-0.5">http://user:pass@host:port</code>。
        </p>
      </div>

      <!-- 生效模块 -->
      <div
        class="divide-y divide-default overflow-hidden rounded-lg border border-default transition-opacity"
        :class="{ 'opacity-60': proxyConfig.mode === 'system' }"
      >
        <div class="flex items-center justify-between gap-4 p-3">
          <div class="min-w-0">
            <p class="text-sm font-medium">元数据资源</p>
            <p class="text-xs text-muted">
              拉取元数据清单、卡池信息与六星干员/武器图标时应用当前代理策略。
            </p>
          </div>
          <USwitch
            v-model="proxyConfig.modules.metadata"
            :disabled="proxyConfig.mode === 'system'"
          />
        </div>

        <div class="flex items-center justify-between gap-4 p-3">
          <div class="min-w-0">
            <p class="text-sm font-medium">软件更新检查</p>
            <p class="text-xs text-muted">
              检查 GitHub Releases 新版本时应用当前代理策略。
            </p>
          </div>
          <USwitch
            v-model="proxyConfig.modules.update"
            :disabled="proxyConfig.mode === 'system'"
          />
        </div>
      </div>

      <!-- 测试结果 -->
      <UAlert
        v-if="testResult"
        :color="testResult.ok ? 'success' : 'error'"
        variant="subtle"
        :icon="testResult.ok ? 'i-lucide-badge-check' : 'i-lucide-triangle-alert'"
        :title="testResult.ok ? '代理连通性测试通过' : '代理连通性测试失败'"
        :description="
          testResult.ok
            ? `HTTP ${testResult.statusCode ?? 200} · 延迟 ${testResult.latencyMs ?? 0} ms（目标：${testResult.targetUrl}）`
            : testResult.error || '无法通过当前代理配置访问测试目标'
        "
      />

      <!-- 操作按钮 -->
      <div class="flex flex-wrap gap-2">
        <UButton
          icon="i-lucide-save"
          color="primary"
          :loading="isSaving"
          @click="onSave"
        >
          保存配置
        </UButton>

        <UButton
          icon="i-lucide-plug-zap"
          color="neutral"
          variant="outline"
          :loading="isTesting"
          @click="onTest"
        >
          连通性测试
        </UButton>
      </div>
    </div>
  </UCard>
</template>

<script setup lang="ts">
import { invoke } from "@tauri-apps/api/core";
import type { ProxyConfig, ProxyMode, ProxyTestResult } from "~/types/gacha";

const toast = useToast();
const { proxyConfig, saveConfig } = useUserStore();

const modeOptions: Array<{ label: string; value: ProxyMode }> = [
  { label: "跟随系统代理", value: "system" },
  { label: "自定义代理", value: "custom" },
  { label: "强制直连（忽略系统代理）", value: "direct" },
];

const isSaving = ref(false);
const isTesting = ref(false);
const testResult = ref<ProxyTestResult | null>(null);

const modeLabel = computed(() => {
  if (proxyConfig.value.mode === "custom") return "自定义代理";
  if (proxyConfig.value.mode === "direct") return "强制直连";
  return "跟随系统代理";
});

const modeBadgeColor = computed(() => {
  if (proxyConfig.value.mode === "custom") return "primary";
  if (proxyConfig.value.mode === "direct") return "warning";
  return "neutral";
});

const modeDescription = computed(() => {
  if (proxyConfig.value.mode === "custom") {
    return "勾选的模块将强制通过下方指定的代理服务器发起请求。";
  }
  if (proxyConfig.value.mode === "direct") {
    return "勾选的模块将忽略系统代理设置，直接连接远端服务器。";
  }
  return "默认读取操作系统或环境变量中的代理配置，适合已开启系统代理的场景。";
});

watch(
  () => [proxyConfig.value.mode, proxyConfig.value.url],
  () => {
    testResult.value = null;
  },
);

const getErrorMessage = (error: unknown, fallback: string) => {
  if (typeof error === "string" && error.trim()) return error.trim();
  if (error instanceof Error && error.message.trim()) return error.message.trim();
  return fallback;
};

const validateCustomUrl = () => {
  if (proxyConfig.value.mode !== "custom") return;
  const trimmed = String(proxyConfig.value.url || "").trim();
  if (!trimmed) {
    throw new Error("自定义代理模式下，请填写代理服务器地址");
  }
  if (!/^(https?|socks5h?):\/\/.+/i.test(trimmed)) {
    throw new Error("代理地址需以 http://、https://、socks5:// 或 socks5h:// 开头");
  }
};

const buildCurrentConfigPayload = (): ProxyConfig => ({
  mode: proxyConfig.value.mode,
  url: String(proxyConfig.value.url || "").trim(),
  modules: {
    metadata: Boolean(proxyConfig.value.modules?.metadata),
    update: Boolean(proxyConfig.value.modules?.update),
  },
});

const onSave = async () => {
  isSaving.value = true;
  try {
    validateCustomUrl();
    proxyConfig.value.url = String(proxyConfig.value.url || "").trim();
    const ok = await saveConfig();
    if (!ok) {
      throw new Error("保存配置失败");
    }
    toast.add({
      title: "网络代理配置已保存",
      description: "新配置已立即对元数据与软件更新检查生效",
      color: "success",
    });
  } catch (err) {
    toast.add({
      title: "保存失败",
      description: getErrorMessage(err, "无法保存网络代理配置"),
      color: "error",
    });
  } finally {
    isSaving.value = false;
  }
};

const onTest = async () => {
  isTesting.value = true;
  testResult.value = null;
  try {
    validateCustomUrl();
    const res = await invoke<ProxyTestResult>("proxy_test_connection", {
      overrideConfig: buildCurrentConfigPayload(),
    });
    testResult.value = res;
  } catch (err) {
    testResult.value = {
      ok: false,
      mode: proxyConfig.value.mode,
      targetUrl: "",
      statusCode: null,
      latencyMs: null,
      error: getErrorMessage(err, "代理连通性测试失败"),
    };
  } finally {
    isTesting.value = false;
  }
};
</script>
