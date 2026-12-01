<script setup lang="ts">
import { computed, ref } from "vue";
import PIcon from "../PIcon.vue";
import { formatMoney, meters, parties, projects } from "../store";
import type { MeterRow, PartyRow, ProjectRow } from "../types";

const props = defineProps<{ kind: "parties" | "projects" | "meters" }>();
const emit = defineEmits<{ "open-dialog": [kind: "import" | "export"] }>();

type Detail = PartyRow | ProjectRow | MeterRow;

const detail = ref<Detail | null>(null);
const detailOpen = ref(false);

const pageTitle = computed(() =>
  props.kind === "parties" ? "往来" : props.kind === "projects" ? "项目" : "电表",
);
const pageSub = computed(() =>
  props.kind === "parties"
    ? "角色只存 party_roles；应收应付由视图派生"
    : props.kind === "projects"
      ? "客户/施工队/业务员只存 project_parties；利润与回本由视图派生"
      : "电表与读数只做辅助核算；电量/电费/分成由视图派生",
);

function openDetail(row: Detail): void {
  detail.value = row;
  detailOpen.value = true;
}

function closeDetail(): void {
  detailOpen.value = false;
}

function isParty(row: Detail): row is PartyRow {
  return "partyNo" in row;
}

function isProject(row: Detail): row is ProjectRow {
  return "projectNo" in row;
}
</script>

<template>
  <div class="p-content">
    <div class="p-page-head">
      <div>
        <h1>{{ pageTitle }}<span class="p-proto">V5</span></h1>
        <p>{{ pageSub }}</p>
      </div>
      <div class="p-page-actions">
        <button class="p-btn" type="button" @click="emit('open-dialog', 'import')">
          <PIcon name="upload" :size="14" />导入
        </button>
        <button class="p-btn primary" type="button" @click="emit('open-dialog', 'import')">
          <PIcon name="plus" :size="14" />新建{{ pageTitle }}
        </button>
      </div>
    </div>

    <div class="p-toolbar">
      <div class="p-chip on">全部<PIcon name="chevronDown" :size="11" /></div>
      <div class="p-chip">状态<PIcon name="chevronDown" :size="11" /></div>
      <div class="p-chip">关键字<PIcon name="search" :size="11" /></div>
      <div class="p-spacer"></div>
      <div class="p-chip"><PIcon name="filter" :size="11" />筛选</div>
    </div>

    <div v-if="kind === 'parties'" class="p-table-card">
      <div class="p-table-top">
        <div class="title">
          <PIcon name="users" :size="12" />往来对象 <b>{{ parties.length }}</b>
        </div>
        <div class="p-spacer"></div>
        <div class="scroll-hint">横向滚动查看更多 →</div>
      </div>
      <div class="p-table-scroll">
        <table class="p-table">
          <colgroup>
            <col style="width: 90px" />
            <col style="width: 120px" />
            <col style="width: 80px" />
            <col style="width: 70px" />
            <col style="width: 80px" />
            <col style="width: 80px" />
            <col style="width: 80px" />
            <col style="width: 50px" />
            <col style="width: 50px" />
          </colgroup>
          <thead>
            <tr>
              <th>编号</th>
              <th>名称</th>
              <th>类别</th>
              <th>角色</th>
              <th class="p-align-right">应收</th>
              <th class="p-align-right">应付</th>
              <th class="p-align-right">净额</th>
              <th>项目</th>
              <th>状态</th>
            </tr>
          </thead>
          <tbody>
            <tr
              v-for="party in parties"
              :key="party.partyNo"
              tabindex="0"
              @click="openDetail(party)"
              @keydown.enter="openDetail(party)"
            >
              <td class="p-mono-cell">{{ party.partyNo }}</td>
              <td>
                <b>{{ party.name }}</b
                ><span class="p-cell-sub">{{ party.code }}</span>
              </td>
              <td>{{ party.category }}</td>
              <td>
                <span v-for="role in party.roles" :key="role" class="p-role">{{ role }}</span>
              </td>
              <td class="p-align-right num">
                {{ party.receivableCents ? formatMoney(party.receivableCents) : "—" }}
              </td>
              <td class="p-align-right num">
                {{ party.payableCents ? formatMoney(party.payableCents) : "—" }}
              </td>
              <td class="p-align-right num" :class="{ danger: party.netCents < 0 }">
                {{ formatMoney(party.netCents) }}
              </td>
              <td>{{ party.projects }}</td>
              <td>
                <span
                  class="p-status"
                  :class="party.status === 'active' ? 'is-settled' : 'is-draft'"
                  >{{ party.status === "active" ? "在用" : "停用" }}</span
                >
              </td>
            </tr>
          </tbody>
        </table>
      </div>
    </div>

    <div v-else-if="kind === 'projects'" class="p-table-card">
      <div class="p-table-top">
        <div class="title">
          <PIcon name="layers" :size="12" />项目档案 <b>{{ projects.length }}</b>
        </div>
        <div class="p-spacer"></div>
        <div class="scroll-hint">横向滚动查看更多 →</div>
      </div>
      <div class="p-table-scroll">
        <table class="p-table">
          <colgroup>
            <col style="width: 120px" />
            <col style="width: 130px" />
            <col style="width: 100px" />
            <col style="width: 90px" />
            <col style="width: 96px" />
            <col style="width: 70px" />
            <col style="width: 90px" />
            <col style="width: 120px" />
            <col style="width: 70px" />
            <col style="width: 56px" />
          </colgroup>
          <thead>
            <tr>
              <th>项目号</th>
              <th>名称</th>
              <th class="p-align-right">合同额</th>
              <th class="p-align-right">毛利</th>
              <th class="p-align-right">投资</th>
              <th class="p-align-right">回本率</th>
              <th>类型</th>
              <th>客户</th>
              <th class="p-align-right">容量</th>
              <th>状态</th>
            </tr>
          </thead>
          <tbody>
            <tr
              v-for="project in projects"
              :key="project.projectNo"
              tabindex="0"
              @click="openDetail(project)"
              @keydown.enter="openDetail(project)"
            >
              <td class="p-mono-cell">{{ project.projectNo }}</td>
              <td>
                <b>{{ project.name }}</b
                ><span class="p-cell-sub">{{ project.code }}</span>
              </td>
              <td class="p-align-right num">
                {{ project.contractAmountCents ? formatMoney(project.contractAmountCents) : "—" }}
              </td>
              <td class="p-align-right num">{{ formatMoney(project.grossCents) }}</td>
              <td class="p-align-right num">
                {{ project.investmentCents ? formatMoney(project.investmentCents) : "—" }}
              </td>
              <td class="p-align-right num">
                {{ project.recoveryRate ? `${project.recoveryRate}%` : "—" }}
              </td>
              <td>{{ project.type }}</td>
              <td>{{ project.customer }}</td>
              <td class="p-align-right num">
                {{ project.capacityKw ? `${project.capacityKw} kW` : "—" }}
              </td>
              <td>
                <span
                  class="p-status"
                  :class="project.status === 'active' ? 'is-settled' : 'is-draft'"
                  >{{ project.status === "active" ? "在建" : "停用" }}</span
                >
              </td>
            </tr>
          </tbody>
        </table>
      </div>
    </div>

    <div v-else class="p-table-card">
      <div class="p-table-top">
        <div class="title">
          <PIcon name="zap" :size="12" />电表与读数 <b>{{ meters.length }}</b>
        </div>
        <div class="p-spacer"></div>
        <div class="scroll-hint">横向滚动查看更多 →</div>
      </div>
      <div class="p-table-scroll">
        <table class="p-table">
          <colgroup>
            <col style="width: 80px" />
            <col style="width: 120px" />
            <col style="width: 70px" />
            <col style="width: 60px" />
            <col style="width: 80px" />
            <col style="width: 90px" />
            <col style="width: 90px" />
            <col style="width: 70px" />
            <col style="width: 80px" />
            <col style="width: 60px" />
          </colgroup>
          <thead>
            <tr>
              <th>表号</th>
              <th>电站</th>
              <th class="p-align-right">电价</th>
              <th class="p-align-right">倍率</th>
              <th>最近期间</th>
              <th class="p-align-right">电量</th>
              <th class="p-align-right">电费</th>
              <th class="p-align-right">分成</th>
              <th class="p-align-right">差异</th>
              <th>状态</th>
            </tr>
          </thead>
          <tbody>
            <tr
              v-for="meter in meters"
              :key="meter.meterNo"
              tabindex="0"
              @click="openDetail(meter)"
              @keydown.enter="openDetail(meter)"
            >
              <td class="p-mono-cell">{{ meter.meterNo }}</td>
              <td>{{ meter.projectName }}</td>
              <td class="p-align-right num">{{ meter.price }}</td>
              <td class="p-align-right num">{{ meter.ratio }}</td>
              <td class="num">{{ meter.lastPeriod }}</td>
              <td class="p-align-right num">{{ meter.energyKwh.toLocaleString() }} kWh</td>
              <td class="p-align-right num">{{ formatMoney(meter.feeCents) }}</td>
              <td class="p-align-right num">{{ meter.shareRatio }}%</td>
              <td class="p-align-right num" :class="{ danger: meter.varianceCents !== 0 }">
                {{ meter.varianceCents ? formatMoney(meter.varianceCents) : "0.00" }}
              </td>
              <td>
                <span
                  class="p-status"
                  :class="meter.status === 'active' ? 'is-settled' : 'is-draft'"
                  >{{ meter.status === "active" ? "在用" : "停用" }}</span
                >
              </td>
            </tr>
          </tbody>
        </table>
      </div>
    </div>

    <div v-if="detailOpen" class="p-scrim" @click="closeDetail"></div>
    <aside
      class="p-drawer"
      :class="{ 'is-open': detailOpen }"
      role="dialog"
      aria-modal="true"
      aria-label="详情"
    >
      <template v-if="detail">
        <div class="p-drawer-head">
          <div class="p-drawer-title">
            <b>{{
              isParty(detail) ? detail.name : isProject(detail) ? detail.name : detail.projectName
            }}</b>
            <span>{{
              isParty(detail)
                ? detail.partyNo
                : isProject(detail)
                  ? detail.projectNo
                  : detail.meterNo
            }}</span>
          </div>
          <div class="p-drawer-nav">
            <button type="button" class="p-drawer-close" aria-label="关闭" @click="closeDetail">
              <PIcon name="close" :size="14" />
            </button>
          </div>
        </div>
        <div class="p-drawer-body">
          <template v-if="isParty(detail)">
            <div class="p-drawer-section" style="margin-top: 0">
              <h4>基础资料</h4>
              <div class="p-field-row">
                <label>业务码</label>
                <div class="p-field-value num">{{ detail.code }}</div>
              </div>
              <div class="p-field-row">
                <label>类别</label>
                <div class="p-field-value">{{ detail.category }}</div>
              </div>
              <div class="p-field-row">
                <label>角色</label>
                <div class="p-field-value">
                  <span v-for="role in detail.roles" :key="role" class="p-role">{{ role }}</span>
                </div>
              </div>
              <div class="p-field-row">
                <label>税号</label>
                <div class="p-field-value num muted">{{ detail.taxNo }}</div>
              </div>
              <div class="p-field-row">
                <label>联系人</label>
                <div class="p-field-value">{{ detail.contact }} · {{ detail.phone }}</div>
              </div>
            </div>
            <div class="p-drawer-section">
              <h4>应收应付（视图派生）</h4>
              <div class="p-metric-grid">
                <div>
                  <span>应收</span><b class="num">{{ formatMoney(detail.receivableCents) }}</b>
                </div>
                <div>
                  <span>已收</span><b class="num">{{ formatMoney(detail.receivedCents) }}</b>
                </div>
                <div>
                  <span>应付</span><b class="num">{{ formatMoney(detail.payableCents) }}</b>
                </div>
                <div>
                  <span>已付</span><b class="num">{{ formatMoney(detail.paidCents) }}</b>
                </div>
                <div>
                  <span>净额</span><b class="num">{{ formatMoney(detail.netCents) }}</b>
                </div>
                <div>
                  <span>项目</span><b>{{ detail.projects }} 个</b>
                </div>
              </div>
            </div>
            <div class="p-drawer-note">
              角色只读自 party_roles；旧金蝶码 / WPS 码只在 external_refs，不作为主字段。
            </div>
          </template>

          <template v-else-if="isProject(detail)">
            <div class="p-drawer-section" style="margin-top: 0">
              <h4>项目档案</h4>
              <div class="p-field-row">
                <label>业务码</label>
                <div class="p-field-value num">{{ detail.code }}</div>
              </div>
              <div class="p-field-row">
                <label>类型</label>
                <div class="p-field-value">{{ detail.type }}</div>
              </div>
              <div class="p-field-row">
                <label>客户</label>
                <div class="p-field-value">
                  {{ detail.customer }}<span class="muted"> · project_parties</span>
                </div>
              </div>
              <div class="p-field-row">
                <label>容量</label>
                <div class="p-field-value num">
                  {{ detail.capacityKw ? `${detail.capacityKw} kW` : "—" }}
                </div>
              </div>
              <div class="p-field-row">
                <label>合同额</label>
                <div class="p-field-value num">{{ formatMoney(detail.contractAmountCents) }}</div>
              </div>
            </div>
            <div class="p-drawer-section">
              <h4>项目财务（视图派生）</h4>
              <div class="p-metric-grid">
                <div>
                  <span>收入</span><b class="num">{{ formatMoney(detail.revenueCents) }}</b>
                </div>
                <div>
                  <span>成本</span><b class="num">{{ formatMoney(detail.costCents) }}</b>
                </div>
                <div>
                  <span>毛利</span><b class="num">{{ formatMoney(detail.grossCents) }}</b>
                </div>
                <div>
                  <span>投资</span><b class="num">{{ formatMoney(detail.investmentCents) }}</b>
                </div>
                <div>
                  <span>回本率</span
                  ><b class="num">{{ detail.recoveryRate ? `${detail.recoveryRate}%` : "—" }}</b>
                </div>
              </div>
            </div>
          </template>

          <template v-else>
            <div class="p-drawer-section" style="margin-top: 0">
              <h4>电表档案</h4>
              <div class="p-field-row">
                <label>电站</label>
                <div class="p-field-value">{{ detail.projectName }}</div>
              </div>
              <div class="p-field-row">
                <label>电价 / 倍率</label>
                <div class="p-field-value num">{{ detail.price }} 元/度 · ×{{ detail.ratio }}</div>
              </div>
              <div class="p-field-row">
                <label>最近期间</label>
                <div class="p-field-value num">{{ detail.lastPeriod }}</div>
              </div>
            </div>
            <div class="p-drawer-section">
              <h4>本期读数（视图派生）</h4>
              <div class="p-metric-grid">
                <div>
                  <span>电量</span><b class="num">{{ detail.energyKwh.toLocaleString() }} kWh</b>
                </div>
                <div>
                  <span>电费</span><b class="num">{{ formatMoney(detail.feeCents) }}</b>
                </div>
                <div>
                  <span>分成</span><b class="num">{{ detail.shareRatio }}%</b>
                </div>
                <div>
                  <span>与电费单差异</span
                  ><b class="num" :class="{ danger: detail.varianceCents }">{{
                    detail.varianceCents ? formatMoney(detail.varianceCents) : "0.00"
                  }}</b>
                </div>
              </div>
            </div>
          </template>
        </div>
        <div class="p-drawer-foot">
          <button class="p-btn" type="button" @click="closeDetail">关闭</button>
          <button class="p-btn" type="button" @click="emit('open-dialog', 'import')">
            编辑（原型）
          </button>
        </div>
      </template>
    </aside>
  </div>
</template>
