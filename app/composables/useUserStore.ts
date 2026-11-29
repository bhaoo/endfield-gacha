import { invoke } from "@tauri-apps/api/core";
import type {
  AppConfig,
  MetadataConfig,
  ProxyConfig,
  User,
  WebDavConfig,
  WebDavStateItem,
} from "~/types/gacha";
import {
  isSystemUid,
} from "~/utils/systemAccount";

const createDefaultWebDavConfig = (): WebDavConfig => ({
  baseUrl: "",
  username: "",
  password: "",
  basePath: "/endfield-gacha",
  autoSync: false,
  silentAutoSync: true,
});

const createDefaultMetadataConfig = (): MetadataConfig => ({
  mode: "auto",
  selectedSourceId: "arkmetadata-github",
  disabledBuiltinIds: [],
  customSources: [],
});

const createDefaultProxyConfig = (): ProxyConfig => ({
  mode: "system",
  url: "",
  modules: {
    metadata: true,
    update: true,
  },
});

export const useUserStore = () => {
  const userList = useState<User[]>("global-user-list", () => []);
  const { isWindows } = usePlatform();
  const updateSeenVersion = useState<string>("global-update-seen-version", () => "");
  const currentUser = useState<string>("current-uid", () => "none");
  const savabled = useState<boolean>("global-savabled", () => false);
  const webdavConfig = useState<WebDavConfig>("global-webdav-config", createDefaultWebDavConfig);
  const webdavState = useState<Record<string, WebDavStateItem>>("global-webdav-state", () => ({}));
  const metadataConfig = useState<MetadataConfig>("global-metadata-config", createDefaultMetadataConfig);
  const proxyConfig = useState<ProxyConfig>("global-proxy-config", createDefaultProxyConfig);

  const getUserKey = (u: User) =>
    u.key || (u.roleId?.roleId ? `${u.uid}_${u.roleId.roleId}` : u.uid);

  // 暂停日志同步入口
  const enableSystemAccountSelectEntry = false;

  // 下拉框只展示完成角色绑定且非日志来源的账号。
  const shouldShowInAccountSelect = (u: User) => {
    const hasUid = Boolean(String(u.uid || "").trim());
    const hasRoleId = Boolean(String(u.roleId?.roleId || "").trim());
    const isLogSource = u.source === "log";
    return (!hasUid || hasRoleId) && !isLogSource;
  };

  const uidList = computed(() =>
    [
      ...(enableSystemAccountSelectEntry && isWindows.value
        ? [
            // 暂停从客户端日志直接识别账号的入口
            // { label: systemUidLabel(SYSTEM_UID_CN), value: SYSTEM_UID_CN },
            // { label: systemUidLabel(SYSTEM_UID_GLOBAL), value: SYSTEM_UID_GLOBAL },
          ]
        : []),
      ...userList.value
        .filter(shouldShowInAccountSelect)
        .map((u) => ({
          label:
            u.roleId?.nickName && u.roleId?.roleId
              ? `${u.roleId.nickName}(${u.roleId.roleId})`
              : u.uid,
          value: getUserKey(u),
        }))
        .filter((item) => !isSystemUid(item.value)),
    ],
  );

  const colorMode = useColorMode();
  const currentTheme = useState<"system" | "light" | "dark">(
    "global-theme",
    () => "system",
  );

  const loadConfig = async () => {
    savabled.value = false;
    try {
      await usePlatform().detect();
      const config = await invoke<AppConfig>("read_config");
      userList.value = Array.isArray(config.users)
        ? config.users.map((u) => ({
            ...u,
            provider: u.provider || "hypergryph",
            source: u.source || (u.token ? "login" : "log"),
            key: getUserKey(u),
          }))
        : [];

      if (config.currentUser) {
        currentUser.value = config.currentUser;
      }

      const savedTheme = config.theme || "system";
      currentTheme.value = savedTheme;
      colorMode.preference = savedTheme;

      updateSeenVersion.value = config.updateSeenVersion || "";
      webdavConfig.value = {
        ...createDefaultWebDavConfig(),
        ...(config.webdav || {}),
      };
      webdavState.value = config.webdavState || {};
      metadataConfig.value = {
        ...createDefaultMetadataConfig(),
        ...(config.metadata || {}),
        disabledBuiltinIds: Array.isArray(config.metadata?.disabledBuiltinIds)
          ? config.metadata.disabledBuiltinIds
          : [],
        customSources: Array.isArray(config.metadata?.customSources)
          ? config.metadata.customSources
          : [],
      };
      proxyConfig.value = {
        ...createDefaultProxyConfig(),
        ...(config.proxy || {}),
        modules: {
          ...createDefaultProxyConfig().modules,
          ...(config.proxy?.modules || {}),
        },
      };
    } catch (e) {
      console.error("加载配置失败", e);
      userList.value = [];
      currentTheme.value = "system";
      updateSeenVersion.value = "";
      webdavConfig.value = createDefaultWebDavConfig();
      webdavState.value = {};
      metadataConfig.value = createDefaultMetadataConfig();
      proxyConfig.value = createDefaultProxyConfig();
    } finally {
      savabled.value = true;
    }
  };

  const saveConfig = async (): Promise<boolean> => {
    if (!savabled.value) {
      console.log("当前状态不允许保存配置");
      return false;
    }
    try {
      const rawMeta = toRaw(metadataConfig.value) || createDefaultMetadataConfig();
      const rawProxy = toRaw(proxyConfig.value) || createDefaultProxyConfig();
      const configData: AppConfig = {
        users: toRaw(userList.value),
        currentUser: currentUser.value,
        theme: currentTheme.value,
        updateSeenVersion: updateSeenVersion.value || "",
        webdav: {
          ...createDefaultWebDavConfig(),
          ...(toRaw(webdavConfig.value) || {}),
        },
        webdavState: toRaw(webdavState.value) || {},
        metadata: {
          ...createDefaultMetadataConfig(),
          ...rawMeta,
          disabledBuiltinIds: [...(rawMeta.disabledBuiltinIds || [])],
          customSources: (rawMeta.customSources || []).map((s) => ({ ...toRaw(s) })),
        },
        proxy: {
          ...createDefaultProxyConfig(),
          ...rawProxy,
          url: String(rawProxy.url || "").trim(),
          modules: {
            ...createDefaultProxyConfig().modules,
            ...(toRaw(rawProxy.modules) || {}),
          },
        },
      };
      await invoke("save_config", { data: configData });
      console.log("配置已同步到硬盘");
      return true;
    } catch (e) {
      console.error("保存配置失败:", e);
      return false;
    }
  };

  watch(currentUser, async (newVal, oldVal) => {
    if (newVal !== oldVal) {
      await saveConfig();
    }
  });

  const setTheme = async (newTheme: "system" | "light" | "dark") => {
    if (currentTheme.value === newTheme) return;

    currentTheme.value = newTheme;
    colorMode.preference = newTheme;

    await saveConfig();
  };

  const setUpdateSeenVersion = async (version: string) => {
    updateSeenVersion.value = String(version || "").trim();
    await saveConfig();
  };

  const addUser = async (newUser: User): Promise<boolean> => {
    const normalized = {
      ...newUser,
      provider: newUser.provider || "hypergryph",
      source: newUser.source || (newUser.token ? "login" : "log"),
      key: getUserKey(newUser),
    };
    const index = userList.value.findIndex((u) => getUserKey(u) === normalized.key);
    if (index !== -1) {
      userList.value[index] = normalized;
    } else {
      userList.value.push(normalized);
    }

    return await saveConfig();
  };

  return {
    userList,
    uidList,
    currentUser,
    loadConfig,
    addUser,
    updateSeenVersion,
    setUpdateSeenVersion,
    currentTheme,
    setTheme,
    saveConfig,
    webdavConfig,
    webdavState,
    metadataConfig,
    proxyConfig,
    getUserKey,
  };
};
