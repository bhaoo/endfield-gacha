<template>
  <!-- 未选择账号 -->
  <div v-if="uid === 'none' || !uid" class="py-16 text-center text-muted">
    <p class="mb-2 text-4xl">👋</p>
    <p class="text-lg font-medium">欢迎使用</p>
    <p class="mt-1 text-sm">请先点击上方「添加账号」，或选择一个已有账号。</p>
  </div>

  <!-- 数据加载中 -->
  <div v-else-if="isUserDataLoading" class="py-16 text-center text-muted">
    <p class="mb-2 text-4xl">⏳</p>
    <p class="text-lg font-medium">正在加载数据...</p>
    <p class="mt-1 text-sm">切换账号时会读取本地记录，请稍等片刻。</p>
  </div>

  <div v-else-if="pools.length === 0" class="py-16 text-center text-muted">
    <p class="mb-2 text-4xl">🎴</p>
    <p class="text-lg font-medium">暂无角色抽卡数据</p>
    <p class="mt-1 text-sm">请先点击左侧「同步」获取干员与武器记录。</p>
  </div>

  <div v-else class="flex flex-col gap-4 md:h-full md:min-h-0 md:flex-row md:overflow-hidden">
    <div
      class="w-full shrink-0 md:w-56 md:pr-1"
    >
      <p class="mb-2 text-xs font-semibold tracking-wider text-muted">卡池类型</p>
      <div class="flex gap-2 overflow-x-auto pb-1 md:flex-col md:overflow-visible md:pb-0">
        <button
          v-for="pool in pools"
          :key="pool.poolId || pool.poolName"
          type="button"
          class="group relative flex shrink-0 flex-col gap-1 overflow-hidden rounded-xl border p-3 text-left transition-colors md:w-full"
          :class="
            selectedTypeKey === pool.poolType
              ? 'border-primary bg-primary/10'
              : 'border-default bg-elevated/40 hover:border-primary/40 hover:bg-elevated'
          "
          @click="selectType(pool.poolType)"
        >
          <img
            v-if="poolImage(pool)"
            :src="poolImage(pool)"
            alt=""
            aria-hidden="true"
            class="pointer-events-none absolute -right-5 -top-3 size-24 select-none object-contain transition-all duration-300 mask-[linear-gradient(to_right,transparent,black_55%)]"
            :class="
              selectedTypeKey === pool.poolType
                ? 'opacity-45 blur-none'
                : 'opacity-20 blur-[2px] group-hover:opacity-35'
            "
          />

          <span class="relative text-sm font-semibold leading-tight">{{ pool.poolName }}</span>
          <span class="relative flex items-center gap-2 text-xs text-muted">
            <span>{{ pool.totalPulls }} 抽</span>
            <UBadge variant="subtle" size="sm" >垫 {{ pool.pityCount }} 抽</UBadge>
          </span>
        </button>
      </div>
    </div>

    <div class="min-w-0 flex-1 space-y-4 md:overflow-y-auto md:pl-1 md:pr-2 pb-0.5" :class="mouseInside ? 'scrollbar-hover' : 'scrollbar-hidden'" @mouseenter="onMouseEnter" @mouseleave="onMouseLeave">
      <template v-if="selectedPool">
        <div class="flex flex-wrap items-center justify-between gap-3">
          <div class="flex items-center gap-3">
            <USelect
              v-if="isSubPoolType && poolOptions.length > 0"
              v-model="selectedPoolKey"
              :items="poolOptions"
              size="md"
              class="w-52"
            />
            <h2 v-else class="text-lg font-bold">{{ selectedPool.poolName }}</h2>

            <UBadge v-if="selectedPool.isCurrentPool" color="primary" variant="subtle" size="sm">
              当前卡池
            </UBadge>
          </div>

          <div class="flex items-center gap-2">
            <UBadge variant="outline">
              当前已垫：{{ selectedPool.pityCount }} 抽
            </UBadge>
            <UBadge
              v-if="bigPity"
              :variant="selectedPool.gotUp6 ? 'solid' : 'outline'"
            >
              <span v-if="selectedPool.gotUp6">已获得当期 UP</span>
              <span v-else>
                大保底: {{ bigPity.count }} / {{ selectedPool.bigPityMax }}
              </span>
            </UBadge>
          </div>
        </div>

        <div v-if="rerunLocalGap" class="rounded-lg border border-warning/40 bg-warning/10 px-3 py-2 text-xs text-muted">
          服务器累计寻访次数为 {{ rerunLocalGap.official }} 次，本地累计寻访记录仅 {{ rerunLocalGap.local }} 次（加急招募不计入累计）。差值原因来自官方已不再保留 90 天之前的历史寻访记录，故无法同步到本地进行补齐；大保底进度将按服务器累计次数计算以确保结果准确。
        </div>

        <div class="grid grid-cols-2 gap-3 sm:grid-cols-4">
          <UCard class="text-center">
            <p class="text-xs text-muted">总抽数</p>
            <p class="mt-1 text-2xl font-bold tabular-nums">{{ selectedPool.totalPulls }}</p>
          </UCard>
          <UCard class="text-center">
            <p class="text-xs text-muted">6★ 出货</p>
            <p class="mt-1 text-2xl font-bold tabular-nums text-orange-400">{{ selectedPool.count6 }}</p>
          </UCard>
          <UCard class="text-center">
            <p class="text-xs text-muted">6★ 概率</p>
            <p class="mt-1 text-2xl font-bold tabular-nums text-orange-400">
              {{ percent(selectedPool.count6, selectedPool.totalPulls) }}%
            </p>
          </UCard>
          <UCard class="relative text-center">
            <UTooltip
              v-if="hasUpPool"
              :text="isUpAvgMode ? '切换查看平均出货' : '切换查看 UP 平均出货'"
              :content="{ side: 'top', sideOffset: 4 }"
            >
              <button
                type="button"
                :aria-label="isUpAvgMode ? '切换查看平均出货' : '切换查看 UP 平均出货'"
                :aria-pressed="isUpAvgMode"
                class="absolute right-2 top-2 inline-flex size-6 cursor-pointer items-center justify-center rounded-md text-muted transition-colors hover:bg-elevated hover:text-highlighted"
                @click="showUpAvg = !showUpAvg"
              >
                <UIcon name="i-lucide-arrow-left-right" class="size-3.5" />
              </button>
            </UTooltip>
            <p class="text-xs text-muted">{{ isUpAvgMode ? 'UP 平均出货' : '平均出货' }}</p>
            <p class="mt-1 text-2xl font-bold tabular-nums">
              {{ avg(isUpAvgMode ? upCount : selectedPool.count6, selectedPool.totalPulls) }} 抽
            </p>
          </UCard>
        </div>

        <div class="grid grid-cols-1 gap-4 lg:grid-cols-2">
          <UCard>
            <template #header>
              <div class="flex items-center justify-between">
                <h3 class="font-semibold">稀有度分布</h3>
                <span class="text-xs text-muted">共 {{ selectedPool.totalPulls }} 抽</span>
              </div>
            </template>
            <PieChart :data="selectedPool" />
          </UCard>

          <UCard>
            <template #header>
              <h3 class="font-semibold">占比明细</h3>
            </template>

            <div class="space-y-3">
              <div
                v-for="row in starRows"
                :key="row.label"
                class="rounded-lg border border-default p-3"
              >
                <div class="flex items-center justify-between">
                  <span class="flex items-center gap-2">
                    <span class="size-2.5 rounded-full" :class="row.dot" />
                    <span class="font-semibold" :class="row.color">{{ row.label }}</span>
                  </span>
                  <span class="text-sm font-bold tabular-nums">{{ row.count }} 个</span>
                </div>
                <div class="mt-2 flex items-center gap-3 text-xs text-muted">
                  <span>占 {{ percent(row.count, selectedPool.totalPulls) }}%</span>
                  <span>平均 {{ avg(row.count, selectedPool.totalPulls) }} 抽/个</span>
                </div>
                <UProgress
                  :model-value="row.count"
                  :max="selectedPool.totalPulls || 1"
                  size="sm"
                  :ui="{indicator: row.progressColor}"
                  class="mt-2"
                />
              </div>
            </div>
          </UCard>
        </div>

        <UCard :ui="{ body: 'p-0 sm:p-0 px-2 sm:px-4' }">
          <template #header>
            <div class="flex items-center justify-between">
              <h3 class="font-semibold">6★ 历史记录</h3>
              <span class="text-xs text-muted">
                出卡 {{ history6.length }} 次 · 歪 {{ offCount }} 次 · UP {{ newCount }} 个
              </span>
            </div>
          </template>

          <div v-if="history6.length > 0" class="divide-y divide-default">
            <div
              v-for="(rec, idx) in history6"
              :key="rec.name + idx"
              class="flex items-center gap-3 py-2.5"
            >
              <!-- 头像（按 charId 匹配元数据缓存，缺失回退 user 图标） -->
              <div class="flex size-10 shrink-0 items-center justify-center overflow-hidden rounded-lg bg-elevated/50">
                <img
                  v-if="charAvatar(rec)"
                  :src="charAvatar(rec)"
                  :alt="rec.name"
                  loading="lazy"
                  class="size-full object-cover object-top"
                  @error="markAssetFailed('char', rec.charId)"
                />
                <UIcon v-else name="i-lucide-user" class="size-5 text-muted" />
              </div>

              <div class="w-32 md:w-44 min-w-0 shrink-0">
                <p class="truncate text-sm font-medium">{{ rec.name }}</p>
                <p
                  v-if="isSubPoolType && historyPoolLabel(rec)"
                  class="flex min-w-0 items-center gap-1 text-xs text-muted"
                  :title="historyPoolTitle(rec)"
                >
                  <span class="truncate">{{ historyPoolLabel(rec) }}</span>
                  <span v-if="rec.poolPull" class="shrink-0 tabular-nums">[{{ rec.poolPull }}]</span>
                </p>
              </div>

              <div class="flex w-24 shrink-0 items-center justify-end gap-1.5">
                <UBadge v-if="rec.isUp" color="primary" variant="subtle" size="sm">UP</UBadge>
                <UBadge v-if="isOff(rec)" color="error" variant="subtle" size="sm">歪</UBadge>
                <UBadge v-else-if="rec.isNew" color="success" variant="subtle" size="sm">新</UBadge>
                <UBadge v-if="rec.isFree" color="warning" variant="subtle" size="sm">加急</UBadge>
              </div>

              <!-- 抽数 + 进度条（满 80） -->
              <div class="min-w-0 flex-1">
                <div class="flex items-center gap-2">
                  <UProgress
                    :model-value="Math.min(rec.pity, 80)"
                    :max="80"
                    class="h-2"
                    :ui="{ indicator: barColor(rec) }"
                  />
                  <span class="w-14 shrink-0 text-right text-sm font-semibold tabular-nums">
                    {{ rec.pity }}<span class="text-xs font-normal text-muted">/80</span>
                  </span>
                </div>
              </div>
            </div>
          </div>

          <div v-else class="py-8 text-center text-sm text-muted">
            暂无 6★ 记录
          </div>
        </UCard>
      </template>

      <div v-else-if="isSystem" class="py-16 text-center text-muted">
        <p class="mb-2 text-4xl">👋</p>
        <p class="text-lg font-medium">欢迎使用 Endfield Gacha !</p>
        <p class="mt-3 text-sm">
          当前选择的账号为 <b>{{ systemLabel }}</b>，即从客户端 WebView 日志中获取寻访记录数据。
        </p>
        <p class="mt-1 text-sm">请先在游戏内打开一次抽卡记录页，再点击左侧「同步」。</p>
      </div>

      <div v-else class="py-16 text-center text-muted">
        <p class="mb-2 text-4xl">🎴</p>
        <p class="text-lg font-medium">暂无角色抽卡数据</p>
        <p class="mt-1 text-sm">请先点击左侧「同步」获取干员与武器记录。</p>
      </div>
    </div>
  </div>
</template>

<script setup lang="ts">
import type { GachaStatistics, HistoryRecord } from '~/types/gacha'
import { sortHistory6Desc } from '~/utils/historySort'
import { isSystemUid, systemUidLabel, SYSTEM_UID_CN } from '~/utils/systemAccount'
import { POOL_NAME_MAP, POOL_INFO_CHAR_POOL_KEYS, SPECIAL_POOL_KEY, RERUN_POOL_KEY, JOINT_POOL_KEY, STANDARD_POOL_KEY, BEGINNER_POOL_KEY, RERUN_BIG_PITY_MAX, resolveBigPity } from '~/utils/gachaCalc'
import specialPoolImg from '~/assets/images/pool/character_special.png'
import standardPoolImg from '~/assets/images/pool/character_standard.png'
import beginnerPoolImg from '~/assets/images/pool/character_beginner.png'
import jointPoolImg from '~/assets/images/pool/character_joint.png'

definePageMeta({
  layout: 'default',
})

const mouseInside = ref(false);
const onMouseEnter = () => mouseInside.value = true;
const onMouseLeave = () =>  mouseInside.value = false;

const SUB_POOL_TYPES: readonly string[] = [SPECIAL_POOL_KEY, RERUN_POOL_KEY]

const POOL_IMAGE_MAP: Record<string, string> = {
  [SPECIAL_POOL_KEY]: specialPoolImg,
  [STANDARD_POOL_KEY]: standardPoolImg,
  [BEGINNER_POOL_KEY]: beginnerPoolImg,
  [JOINT_POOL_KEY]: jointPoolImg,
  [RERUN_POOL_KEY]: specialPoolImg
}

const { getCharIconUrl, markAssetFailed } = useMetadata()
const charAvatar = (rec: HistoryRecord) => getCharIconUrl(rec.charId)

const { charStatistics, poolInfoById } = useGachaSync()
const { currentUser: uid } = useUserStore()
const isUserDataLoading = useState<boolean>('gacha-user-data-loading', () => false)
const isSystem = computed(() => isSystemUid(uid.value))
const systemLabel = computed(() => systemUidLabel(uid.value || SYSTEM_UID_CN))

const subPoolStats = computed<GachaStatistics[]>(() =>
  (charStatistics.value || []).filter((s) => SUB_POOL_TYPES.includes(s.poolType || '')),
)

const singlePools = computed<GachaStatistics[]>(() =>
  (charStatistics.value || []).filter((s) => !SUB_POOL_TYPES.includes(s.poolType || '')),
)

// 跨子池聚合
const aggregatePools = (
  list: GachaStatistics[],
  poolType: string,
  poolName: string,
): GachaStatistics => {
  const current = list.find((s) => s.isCurrentPool) || list[0]!
  const sum = (pick: (s: GachaStatistics) => number) =>
    list.reduce((acc, s) => acc + (pick(s) || 0), 0)

  return {
    poolType,
    poolId: `${poolType}_all`,
    poolName,
    totalPulls: sum((s) => s.totalPulls),
    // 垫抽跨池继承，取当前池的实时进度
    pityCount: current.pityCount,
    bigPityMax: current.bigPityMax,
    bigPityRemaining: current.bigPityRemaining,
    paidPulls: sum((s) => s.paidPulls || 0),
    count6: sum((s) => s.count6),
    count5: sum((s) => s.count5),
    count4: sum((s) => s.count4),
    history6: sortHistory6Desc(list.flatMap((s) => s.history6 || [])),
  }
}

// 卡池类型列表
const pools = computed<GachaStatistics[]>(() => {
  const list: GachaStatistics[] = []
  for (const poolType of SUB_POOL_TYPES) {
    const sub = subPoolStats.value.filter((s) => s.poolType === poolType)
    if (sub.length > 0) {
      list.push(aggregatePools(sub, poolType, POOL_NAME_MAP[poolType] || poolType))
    }
  }
  list.push(...singlePools.value)
  return list
})

// 子卡池选项：全部卡池
const ALL_SUB_POOLS_VALUE = '__all__'

const poolOptions = computed(() => {
  const sub = subPoolStats.value.filter((s) => s.poolType === selectedTypeKey.value)
  if (sub.length <= 0) return []
  return [
    { label: '全部卡池', value: ALL_SUB_POOLS_VALUE },
    ...sub.map((s) => ({
      label: subPoolLabel(s),
      value: s.poolId as string,
    })),
  ]
})

// 重构寻访卡池名带版本后缀（如「河流的女儿#2」），优先取 poolInfo.version_num，缺失回退记录内的 poolVersion
const subPoolLabel = (s: GachaStatistics) => {
  const versionNum =
    poolInfoById.value[s.poolId || '']?.version_num ||
    (s.latestPoolVersion ? String(s.latestPoolVersion) : '')
  return s.poolType === RERUN_POOL_KEY && versionNum ? `${s.poolName}#${versionNum}` : s.poolName
}

const resolvePositiveVersion = (value: unknown): string => {
  const num = Number(value)
  return Number.isInteger(num) && num > 0 ? String(num) : ''
}

// 6★ 历史记录单条卡池名：重构寻访按记录自身复刻版本附带 #N 后缀，缺失时回退 poolInfo.version_num
const historyPoolLabel = (rec: HistoryRecord): string => {
  const poolName = String(rec.poolName || '').trim()
  if (!poolName) return ''
  if (!isRerunPoolType.value) return poolName

  const versionNum =
    resolvePositiveVersion(rec.poolVersion) ||
    resolvePositiveVersion(poolInfoById.value[rec.poolId || '']?.version_num)
  return versionNum ? `${poolName}#${versionNum}` : poolName
}

const historyPoolTitle = (rec: HistoryRecord): string => {
  const label = historyPoolLabel(rec)
  if (!label) return ''
  return rec.poolPull ? `${label} [${rec.poolPull}]` : label
}

// 当前类型下「全部卡池」的聚合视图
const allSubPoolsStat = computed<GachaStatistics | undefined>(() => {
  const sub = subPoolStats.value.filter((s) => s.poolType === selectedTypeKey.value)
  if (sub.length <= 0) return undefined
  return aggregatePools(sub, selectedTypeKey.value, '全部卡池')
})

const selectedPoolKey = ref<string>(ALL_SUB_POOLS_VALUE)
const selectedTypeKey = ref<string>(SPECIAL_POOL_KEY)

// 当前类型是否为多卡池类型
const isSubPoolType = computed(() => SUB_POOL_TYPES.includes(selectedTypeKey.value))

const isAllSubPoolsSelected = computed(
  () => isSubPoolType.value && selectedPoolKey.value === ALL_SUB_POOLS_VALUE,
)

const selectedPool = computed<GachaStatistics | undefined>(() => {
  if (isSubPoolType.value) {
    if (selectedPoolKey.value === ALL_SUB_POOLS_VALUE) return allSubPoolsStat.value
    const sub = subPoolStats.value.filter((s) => s.poolType === selectedTypeKey.value)
    return (
      sub.find((s) => s.poolId === selectedPoolKey.value) ||
      allSubPoolsStat.value
    )
  }
  return pools.value.find((p) => p.poolType === selectedTypeKey.value)
})

const poolImage = (pool: GachaStatistics) => POOL_IMAGE_MAP[pool.poolType || ''] || ''

const isRerunPoolType = computed(() => selectedTypeKey.value === RERUN_POOL_KEY)

const bigPity = computed(() => {
  const pool = selectedPool.value
  if (!pool || isAllSubPoolsSelected.value) return null
  if (pool.poolType !== RERUN_POOL_KEY && pool.poolType !== SPECIAL_POOL_KEY) return null
  return resolveBigPity(pool)
})

/**
 * 本地重构寻访记录少于服务器累计次数
 *
 * 差值来自官方已不再保留近 90 天前的历史寻访记录，本地无法通过同步补齐，大保底进度优先取官方累计次数。
 */
const rerunLocalGap = computed(() => {
  if (!isRerunPoolType.value) return null
  if (isAllSubPoolsSelected.value) return null

  const pool = selectedPool.value
  if (!pool) return null

  const official = pool.officialTotalCount
  const local = pool.paidPulls || 0
  if (official === undefined || official <= local) return null

  return { official, local }
})

// 切换卡池类型：多卡池类型重置为「全部卡池」视图
const selectType = (poolType?: string) => {
  if (!poolType) return
  selectedTypeKey.value = poolType
  if (SUB_POOL_TYPES.includes(poolType)) {
    selectedPoolKey.value = ALL_SUB_POOLS_VALUE
  }
}

const history6 = computed(() => selectedPool.value?.history6 || [])

const offCount = computed(() => history6.value.filter((r) => isOff(r)).length)
const newCount = computed(() => history6.value.filter((r) => !!r.isNew).length)
const upCount = computed(() => history6.value.filter((r) => !!r.isUp).length)
const hasUpPool = computed(() => {
  const pool = selectedPool.value
  if (!pool) return false
  return (
    (POOL_INFO_CHAR_POOL_KEYS as readonly string[]).includes(pool.poolType || '') ||
    Boolean(pool.up6Id || pool.up6Ids?.length)
  )
})
const showUpAvg = useState<boolean>('gacha-avg-pull-up-mode', () => false)
const isUpAvgMode = computed(() => hasUpPool.value && showUpAvg.value)

const isOff = (rec: HistoryRecord) => !!rec.up6Id && rec.isUp === false

const percent = (count: number, total: number) => {
  if (total <= 0) return '0.00'
  return ((count / total) * 100).toFixed(2)
}

const avg = (count: number, total: number) => {
  if (count <= 0) return '0.00'
  return (total / count).toFixed(1)
}

// 进度条颜色：UP+加急 → 金红渐变；UP 非加急 或 非 UP+加急 → 橙；非 UP 非加急（歪）→ 黄
const barColor = (rec: HistoryRecord) => {
  const isUp = !!rec.isUp
  const isFree = !!rec.isFree
  if (isUp && isFree) {
    return 'bg-[linear-gradient(90deg,#fde047,#fbbf24,#f59e0b,#dc2626,#7f1d1d)]'
  }
  if ((isUp && !isFree) || (!isUp && isFree)) return 'bg-orange-400'
  return 'bg-yellow-400'
}

const starRows = computed(() => {
  const s = selectedPool.value
  if (!s) return []
  return [
    { label: '6★', count: s.count6, color: 'text-orange-400', dot: 'bg-orange-400', progressColor: 'bg-orange-400' },
    { label: '5★', count: s.count5, color: 'text-yellow-400', dot: 'bg-yellow-400', progressColor: 'bg-yellow-400' },
    { label: '4★', count: s.count4, color: 'text-purple-500', dot: 'bg-purple-500', progressColor: 'bg-purple-500' },
  ]
})
</script>