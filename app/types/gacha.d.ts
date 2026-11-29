export interface User {
  key?: string;
  uid: string;
  token: string;
  provider?: 'hypergryph' | 'gryphline';
  roleId?: UserRole;
  source?: 'login' | 'log' | 'remote';
}

export interface UserRole {
  serverId: string;
  serverName: string;
  nickName: string;
  roleId: string;
}

export interface AppConfig {
  users: User[];
  currentUser?: string;
  theme?: 'system' | 'light' | 'dark';
  updateSeenVersion?: string;
  webdav?: WebDavConfig;
  webdavState?: Record<string, WebDavStateItem>;
  metadata?: MetadataConfig;
  proxy?: ProxyConfig;
}

export type ProxyMode = 'system' | 'custom' | 'direct';

export interface ProxyModulesConfig {
  metadata: boolean;
  update: boolean;
}

export interface ProxyConfig {
  mode: ProxyMode;
  url: string;
  modules: ProxyModulesConfig;
}

export interface ProxyTestResult {
  ok: boolean;
  mode: string;
  targetUrl: string;
  statusCode: number | null;
  latencyMs: number | null;
  error: string | null;
}

export interface MetadataSourceConfig {
  id: string;
  name: string;
  baseUrl: string;
  enabled: boolean;
  builtin?: boolean;
}

export interface MetadataConfig {
  mode: 'auto' | 'manual';
  selectedSourceId: string;
  disabledBuiltinIds: string[];
  customSources: MetadataSourceConfig[];
}

export interface SourceProbeResult {
  id: string;
  name: string;
  baseUrl: string;
  ok: boolean;
  latencyMs: number | null;
  packageVersion: string | null;
  error: string | null;
  checkedAt: string;
}

export interface MetadataCacheStats {
  cachedCount: number;
  totalCount: number;
  cachedBytes: number;
  totalBytes: number;
}

export interface MetadataSnapshot {
  hasLocalManifest: boolean;
  packageVersion: string;
  generatedAt: string;
  metadataChecksum: string;
  activeSourceId: string;
  activeSourceName: string;
  lastCheckedAt: string;
  lastSyncedAt: string;
  lastError: string;
  sources: MetadataSourceConfig[];
  sourceProbes: SourceProbeResult[];
  charIconHashes: Record<string, string>;
  weaponIconHashes: Record<string, string>;
  cacheStats: MetadataCacheStats;
}

export interface MetadataCheckUpdateResult {
  hasUpdate: boolean;
  isFirstInit: boolean;
  localVersion: string;
  remoteVersion: string;
  activeSourceId: string;
  activeSourceName: string;
  sourceProbes: SourceProbeResult[];
}

export interface MetadataSyncCoreResult {
  updated: boolean;
  poolInfoUpdated: boolean;
  poolInfoAdded: number;
  poolInfoPatched: number;
  refreshedImages: number;
  prunedImages: number;
  snapshot: MetadataSnapshot;
}

export interface MetadataPrefetchProgress {
  completed: number;
  total: number;
  skipped: number;
  downloaded: number;
  failed: number;
  downloadedBytes: number;
}

export interface MetadataPrefetchResult {
  total: number;
  skipped: number;
  downloaded: number;
  failed: number;
  downloadedBytes: number;
  snapshot: MetadataSnapshot;
}

export interface MetadataTestSourceResult {
  ok: boolean;
  normalizedBaseUrl: string;
  manifestUrl: string;
  latencyMs: number | null;
  packageVersion: string | null;
  fileCount: number | null;
  error: string | null;
}

export interface WebDavConfig {
  baseUrl: string;
  username: string;
  password: string;
  basePath: string;
  autoSync: boolean;
  silentAutoSync: boolean;
}

export interface WebDavStateItem {
  lastLocalHash: string;
  lastRemoteHash: string;
  lastSyncAt: string;
}

export interface WebDavSyncResult {
  accountKey: string;
  status: 'noop' | 'uploaded' | 'downloaded' | 'merged';
  message: string;
  warning?: string;
  localChanged: boolean;
  manifestUpdated: boolean;
  updatedAt: string;
}

export interface WebDavRestoreAccount {
  key: string;
  provider: 'hypergryph' | 'gryphline';
  uid: string;
  roleId: UserRole;
  updatedAt: string;
}

export interface WebDavRestoreResult {
  restored: string[];
  currentUser?: string;
}

export interface WebDavBatchSyncResult {
  total: number;
  skipped: number;
  failed: Array<{
    accountKey: string;
    message: string;
  }>;
  results: WebDavSyncResult[];
}

export interface HgApiResponse<T = any> {
  status: number;
  msg: string;
  data: T;
}

export interface HgGameBindingsData {
  list: GameAppInfo[];
}

export interface GameAppInfo {
  appCode: string;
  appName: string;
  supportMultiServer: boolean;
  bindingList: BindingAccount[];
}

export interface BindingAccount {
  uid: string;
  channelMasterId: number;
  channelName: string;
  isOfficial: boolean;
  isDefault: boolean;
  isDeleted: boolean;
  isBanned: boolean;
  registerTs: number;
  roles: GameRole[];
}

export interface GameRole {
  roleId: string;
  nickName: string;
  level: number;
  serverId: string;
  serverName: string;
  isDefault: boolean;
  isBanned: boolean;
  registerTs: number;
}

export type UserBindingsResponse = HgApiResponse<HgGameBindingsData>;

export interface EndFieldCharInfo {
  charId: string;
  charName: string;
  gachaTs: string;
  kind?: string;
  isFree: boolean;
  isNew: boolean;
  poolId: string;
  poolName: string;
  rarity: number;
  seqId: string;
  // 卡池版本号（重构寻访 #N 用）
  poolVersion?: number | null;
  poolType?: string;
  // 展示名称；奖励为奖励名，抽卡为干员名
  nameText?: string;
}

export interface EndFieldWeaponInfo {
  poolId: string;
  poolName: string;
  weaponId: string;
  weaponName: string;
  weaponType: string;
  rarity: number;
  isNew: boolean;
  gachaTs: string;
  seqId: string;
  // 记录类型：申领为 draw，奖励为 gift_*
  kind?: string;
  poolVersion?: number | null;
  poolType?: string;
  nameText?: string;
}

export interface GachaItem {
  seqId: string;
  [key: string]: any;
}

export interface EndFieldGachaData {
  list: EndFieldCharInfo[];
  hasMore: boolean;
}

export interface HistoryRecord {
  name: string;
  charId?: string;
  weaponId?: string;
  pity: number;
  poolPull?: number;
  isNew: boolean;
  isFree?: boolean;
  isUp?: boolean;
  poolId?: string;
  poolName?: string;
  poolVersion?: number;
  up6Id?: string;
  up6Ids?: string[];
  // 用于跨卡池合并历史时排序
  gachaTs?: string;
  seqId?: string;
}

export interface RerunCountEntry {
  poolId: string;
  poolName: string;
  totalPullCount: number;
  online?: boolean;
  imageUrl?: string;
}

export type RerunCountMap = Record<string, number>;

export interface GachaStatistics {
  poolName: string;
  poolId?: string;
  poolType?: string;
  isCurrentPool?: boolean;
  totalPulls: number;
  paidPulls?: number;
  freePulls?: number;
  pityCount: number;
  bigPityMax?: number;
  bigPityCount?: number;
  bigPityRemaining?: number;
  /** 重构类型卡池官方累计寻访次数 */
  officialTotalCount?: number;
  /** 重构寻访记录中的最新卡池版本号（poolInfo 缺少 version_num 时回退使用） */
  latestPoolVersion?: number;
  up6Id?: string;
  up6Ids?: string[];
  gotUp6?: boolean;
  count6: number;
  count5: number;
  count4: number;
  history6: HistoryRecord[]; 
}

export interface EndfieldGachaParams {
  pool_id: string;
  u8_token: string;
  platform: string;
  channel: string;
  subChannel: string;
  lang: string;
  server: string;
  [key: string]: string | undefined;
}

export interface PoolInfoEntry {
  pool_id: string;
  pool_gacha_type: string;
  pool_name: string;
  pool_type: string;
  up6_id: string;
  up6_ids?: string[];
  /** 重构寻访的卡池版本号（#1 / #2 / #3），仅该类卡池有值 */
  version_num?: string;
}
