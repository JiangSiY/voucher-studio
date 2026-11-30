<script setup lang="ts">
/**
 * 主数据页（批一）：往来对象（客户/供应商）+ 项目档案。
 *
 * 为什么要有这一页：七类单据的必填校验与归档名都要引用「对方」「项目」，
 * 而纯 Web 版没有桌面壳的本地表格可手改——主数据必须能在界面里维护（方案 §3.5）。
 *
 * 口径（与后端 `services/master_data.rs` 一致，前端不另算）：
 * - 客户与供应商**共用一张表**，用 `kind` 区分；
 * - 同名允许，但同名且备注为空会被服务端拒绝（备注就是区分依据）；
 * - 项目名重复**不阻止**创建（进每周巡检报警），前端不做唯一性预检；
 * - 停用只置 `status=inactive`，不物理删除，可再启用；
 * - 错误文案一律用服务端返回的 message（toastError），前端不重写业务规则。
 */
import { computed, onMounted, ref } from "vue";
import FluentIcon from "../components/FluentIcon.vue";
import {
  api,
  type Counterparty,
  type CounterpartyInput,
  type Project,
  type ProjectInput,
  type ProjectMaster,
  type ProjectUpdateInput,
} from "../api/client";
import { toast, toastError } from "../stores/toast";

type Kind = "customer" | "supplier";

const KINDS: { key: Kind; label: string }[] = [
  { key: "customer", label: "客户" },
  { key: "supplier", label: "供应商" },
];

const loading = ref(false);
const error = ref("");
const includeInactive = ref(false);
const parties = ref<Counterparty[]>([]);
const projects = ref<Project[]>([]);
const busy = ref(false);

/** 编辑中的往来对象（null = 表单关闭；id=null 表示新建） */
const partyForm = ref<(CounterpartyInput & { id: string | null }) | null>(null);
/** 编辑中的项目（null = 表单关闭；id=null 表示新建） */
const projectForm = ref<
  (ProjectInput & { id: string | null; capacityKwText: string; signDate: string }) | null
>(null);

/**
 * P3 九项资料（合同编号 / 付款条件 / 投资比例 / 并网日期 / 业务员 / 施工队 / 归档三件套）。
 *
 * 为什么单独一块表单：这九列属于 `project_master_update` 那套接口（`ProjectMaster`），
 * 而本页原有的「项目」表单走的是批一的老接口（`Project`：customerKey / bizType / moduleSpec，
 * 同一张 `projects` 表、另一套字段形状）。九列**只能**从 `project_master_update` 写，
 * 老接口不带这九列；两套接口合并属另一单，本页先各走各的，避免只改一项却把整行覆盖。
 */
type P3Form = {
  id: string;
  code: string;
  name: string;
  contractNo: string;
  paymentTerms: string;
  investRatioText: string;
  gridDate: string;
  salesperson: string;
  buildTeam: string;
  archiveContract: boolean;
  archiveAcceptance: boolean;
  archiveInvoice: boolean;
  /** 打开表单时的服务端值：提交时用它算 diff，未改动的键不进载荷 */
  original: ProjectMaster;
};
const p3Form = ref<P3Form | null>(null);
const p3Error = ref("");

async function loadAll() {
  loading.value = true;
  error.value = "";
  try {
    const [p, j] = await Promise.all([
      api.counterpartyList({ includeInactive: includeInactive.value }),
      api.projectList({ includeInactive: includeInactive.value }),
    ]);
    parties.value = p;
    projects.value = j;
  } catch (e) {
    error.value = String(e);
    toastError(e);
  } finally {
    loading.value = false;
  }
}

const customerNameByKey = computed(() => {
  const map = new Map<string, string>();
  for (const p of parties.value) map.set(p.id, p.name);
  return map;
});

function customerLabel(key: string): string {
  if (!key) return "—";
  return customerNameByKey.value.get(key) ?? `#${key}`;
}

function startCreateParty(kind: Kind) {
  partyForm.value = {
    id: null,
    kind,
    name: "",
    shortName: "",
    taxNo: "",
    contact: "",
    remark: "",
  };
}

function startEditParty(p: Counterparty) {
  partyForm.value = {
    id: p.id,
    kind: p.kind,
    name: p.name,
    shortName: p.shortName,
    taxNo: p.taxNo,
    contact: p.contact,
    remark: p.remark,
  };
}

async function saveParty() {
  const f = partyForm.value;
  if (!f || busy.value) return;
  busy.value = true;
  try {
    const input: CounterpartyInput = {
      kind: f.kind,
      name: f.name.trim(),
      shortName: f.shortName ?? "",
      taxNo: f.taxNo ?? "",
      contact: f.contact ?? "",
      remark: f.remark ?? "",
    };
    const saved =
      f.id === null
        ? await api.counterpartyCreate(input)
        : await api.counterpartyUpdate(f.id, input);
    toast.success(`已保存往来对象「${saved.name}」`);
    partyForm.value = null;
    await loadAll();
  } catch (e) {
    toastError(e);
  } finally {
    busy.value = false;
  }
}

async function toggleParty(p: Counterparty) {
  if (busy.value) return;
  busy.value = true;
  try {
    if (p.status === "active") {
      await api.counterpartyDeactivate(p.id);
      toast.success(`已停用「${p.name}」（历史单据仍显示原名）`);
    } else {
      await api.counterpartyActivate(p.id);
      toast.success(`已启用「${p.name}」`);
    }
    await loadAll();
  } catch (e) {
    toastError(e);
  } finally {
    busy.value = false;
  }
}

function startCreateProject() {
  projectForm.value = {
    id: null,
    customerKey: "",
    name: "",
    bizType: "",
    moduleSpec: "",
    signDate: "",
    remark: "",
    capacityKwText: "",
  };
}

function startEditProject(p: Project) {
  projectForm.value = {
    id: p.id,
    customerKey: p.customerKey,
    name: p.name,
    bizType: p.bizType,
    moduleSpec: p.moduleSpec,
    signDate: p.signDate ?? "",
    remark: p.remark,
    capacityKwText: p.capacityKw === null ? "" : String(p.capacityKw),
  };
}

function parseCapacity(text: string): number | null {
  const raw = text.trim();
  if (!raw) return null;
  const n = Number(raw);
  return Number.isFinite(n) ? n : null;
}

async function saveProject() {
  const f = projectForm.value;
  if (!f || busy.value) return;
  busy.value = true;
  try {
    const payload: ProjectInput = {
      customerKey: f.customerKey,
      name: f.name.trim(),
      bizType: f.bizType ?? "",
      moduleSpec: f.moduleSpec ?? "",
      signDate: f.signDate ? f.signDate : null,
      capacityKw: parseCapacity(f.capacityKwText),
      remark: f.remark ?? "",
    };
    const saved =
      f.id === null ? await api.projectCreate(payload) : await api.projectUpdate(f.id, payload);
    toast.success(`已保存项目「${saved.name}」`);
    projectForm.value = null;
    await loadAll();
  } catch (e) {
    toastError(e);
  } finally {
    busy.value = false;
  }
}

async function toggleProject(p: Project) {
  if (busy.value) return;
  busy.value = true;
  try {
    if (p.status === "active") {
      await api.projectDeactivate(p.id);
      toast.success(`已停用项目「${p.name}」`);
    } else {
      await api.projectActivate(p.id);
      toast.success(`已启用项目「${p.name}」`);
    }
    await loadAll();
  } catch (e) {
    toastError(e);
  } finally {
    busy.value = false;
  }
}

/**
 * 打开九项表单：按 id 从 `project_master_list` 取那一行（懒加载——九列不在老接口的列表里）。
 *
 * 用懒加载而不是挂载时就拉全表：`project_master_list` 对 `code` 为 NULL 的历史行会整表报错，
 * 那样会把整页拖垮；只在用户点「九项」时拉一次，失败就原样提示、页面其余部分照常可用。
 */
async function openP3(p: Project) {
  try {
    const rows = await api.projectMasterList({ includeInactive: true });
    const m = rows.find((r) => r.id === p.id) ?? rows.find((r) => r.code === p.id);
    if (!m) {
      toast.danger(`没找到项目「${p.name}」的 P3 资料行（id=${p.id}）；请刷新后重试`);
      return;
    }
    p3Error.value = "";
    p3Form.value = {
      id: m.id,
      code: m.code,
      name: m.name,
      contractNo: m.contractNo ?? "",
      paymentTerms: m.paymentTerms ?? "",
      investRatioText: String(m.investRatio ?? 100),
      gridDate: m.gridDate ?? "",
      salesperson: m.salesperson ?? "",
      buildTeam: m.buildTeam ?? "",
      archiveContract: m.archiveContract === 1,
      archiveAcceptance: m.archiveAcceptance === 1,
      archiveInvoice: m.archiveInvoice === 1,
      original: m,
    };
  } catch (e) {
    toastError(e);
  }
}

/** `YYYY-MM-DD` 的 4-2-2 零填充形状（与后端 `check_grid_date` 第一步一致） */
const GRID_DATE_SHAPE = /^\d{4}-\d{2}-\d{2}$/;

/** 形状过了还要过真日历（后端第二步用 `NaiveDate`；这里用 UTC 回读比对，`2026-02-30` 会被拒） */
function isRealDate(text: string): boolean {
  if (!GRID_DATE_SHAPE.test(text)) return false;
  const d = new Date(`${text}T00:00:00Z`);
  if (Number.isNaN(d.getTime())) return false;
  return d.toISOString().slice(0, 10) === text;
}

/**
 * 保存九项。载荷规则（与后端 `update_project` 的 `Option<String>` 语义对齐）：
 * - **未触碰的键一律不发**：后端 `None` = 保留原值；显式不发才能把「没动」与「改成空」分开，
 *   也便于验收时逐键核对载荷（避免前端把没动的字段清空）；
 * - 文本项被用户清空 → 发 `""`：这是唯一的清空入口（`Some("")` 写空，`None` 不动）；
 * - 投资比例无「清空」语义（默认 100），输入框留空 = 不改；越界在前端先拦，文案照后端；
 * - 归档三件套是「是否已完成」标记，只发变过的那个（0/1），文件本体走附件体系。
 */
async function saveP3() {
  const f = p3Form.value;
  if (!f || busy.value) return;
  p3Error.value = "";
  const payload: ProjectUpdateInput = { id: f.id };
  const setText = (
    key: "contractNo" | "paymentTerms" | "salesperson" | "buildTeam",
    next: string,
    prev: string | null,
  ) => {
    const n = next.trim();
    const o = (prev ?? "").trim();
    if (n !== o) payload[key] = n;
  };
  try {
    setText("contractNo", f.contractNo, f.original.contractNo);
    setText("paymentTerms", f.paymentTerms, f.original.paymentTerms);
    setText("salesperson", f.salesperson, f.original.salesperson);
    setText("buildTeam", f.buildTeam, f.original.buildTeam);

    const ratioText = f.investRatioText.trim();
    if (ratioText !== "") {
      const ratio = Number(ratioText);
      if (!Number.isFinite(ratio) || ratio < 0 || ratio > 100) {
        throw new Error(`投资比例必须在 0–100 之间（百分比），收到 ${ratioText}`);
      }
      if (ratio !== f.original.investRatio) payload.investRatio = ratio;
    }

    const grid = f.gridDate.trim();
    const gridPrev = (f.original.gridDate ?? "").trim();
    if (grid !== gridPrev) {
      if (grid !== "" && !isRealDate(grid)) {
        throw new Error(`并网日期「${grid}」格式应为 YYYY-MM-DD`);
      }
      payload.gridDate = grid;
    }

    const flag = (
      key: "archiveContract" | "archiveAcceptance" | "archiveInvoice",
      next: boolean,
      prev: number,
    ) => {
      const v = next ? 1 : 0;
      if (v !== prev) payload[key] = v as 0 | 1;
    };
    flag("archiveContract", f.archiveContract, f.original.archiveContract);
    flag("archiveAcceptance", f.archiveAcceptance, f.original.archiveAcceptance);
    flag("archiveInvoice", f.archiveInvoice, f.original.archiveInvoice);

    if (Object.keys(payload).length === 1) {
      p3Form.value = null;
      toast.success("九项资料没有改动，未提交");
      return;
    }
  } catch (e) {
    // 前端拦下的与后端同一句话，写在表单里（不必发一次必被拒的请求）
    p3Error.value = e instanceof Error ? e.message : String(e);
    return;
  }

  busy.value = true;
  try {
    const saved = await api.projectMasterUpdate(payload);
    toast.success(`已保存「${saved.name}」的九项资料`);
    p3Form.value = null;
    await loadAll();
  } catch (e) {
    // 后端原文照登（toastError 取 error.message，不美化、不吞）
    toastError(e);
  } finally {
    busy.value = false;
  }
}

const activeParties = computed(() => parties.value.filter((p) => p.status === "active"));

const kindLabel: Record<Kind, string> = { customer: "客户", supplier: "供应商" };

onMounted(() => {
  void loadAll();
});
</script>

<template>
  <div class="page page--wide">
    <h1 class="sr-only">主数据</h1>
    <div class="md-toolbar">
      <div>
        <h2 class="md-title">主数据</h2>
        <p class="md-hint">
          七类单据里的「对方」「项目」都引用这里；停用不删除，历史单据仍显示原名。
        </p>
      </div>
      <label class="md-switch">
        <input v-model="includeInactive" type="checkbox" @change="loadAll()" />
        <span>显示已停用</span>
      </label>
    </div>

    <p v-if="error" class="wb-empty">{{ error }}</p>

    <!-- ===== 往来对象 ===== -->
    <section class="data-panel md-panel" aria-label="往来对象">
      <div class="md-panel-head">
        <h3>
          往来对象<span class="md-count">{{ parties.length }}</span>
        </h3>
        <div class="md-actions">
          <button class="btn btn-sm" type="button" @click="startCreateParty('customer')">
            <FluentIcon name="plus" :size="14" />
            <span>新建客户</span>
          </button>
          <button class="btn btn-sm" type="button" @click="startCreateParty('supplier')">
            <FluentIcon name="plus" :size="14" />
            <span>新建供应商</span>
          </button>
        </div>
      </div>

      <form v-if="partyForm" class="md-form" @submit.prevent="saveParty()">
        <label class="md-field">
          <span>类型</span>
          <select v-model="partyForm.kind" class="input">
            <option v-for="k in KINDS" :key="k.key" :value="k.key">{{ k.label }}</option>
          </select>
        </label>
        <label class="md-field">
          <span>名称</span>
          <input
            v-model="partyForm.name"
            class="input"
            required
            placeholder="如：张三 / 某某电气"
          />
        </label>
        <label class="md-field">
          <span>简称</span>
          <input v-model="partyForm.shortName" class="input" placeholder="归档名用" />
        </label>
        <label class="md-field">
          <span>税号</span>
          <input v-model="partyForm.taxNo" class="input" />
        </label>
        <label class="md-field">
          <span>联系人</span>
          <input v-model="partyForm.contact" class="input" />
        </label>
        <label class="md-field md-field-wide">
          <span>备注<span class="md-req">同名必填（区分依据）</span></span>
          <input v-model="partyForm.remark" class="input" placeholder="同名客户/供应商必须填备注" />
        </label>
        <div class="md-form-actions">
          <button class="btn btn-primary btn-sm" type="submit" :disabled="busy">
            {{ busy ? "保存中…" : "保存" }}
          </button>
          <button class="btn btn-sm" type="button" @click="partyForm = null">取消</button>
        </div>
      </form>

      <table v-if="parties.length" class="md-table">
        <thead>
          <tr>
            <th scope="col">类型</th>
            <th scope="col">名称</th>
            <th scope="col">简称</th>
            <th scope="col">税号</th>
            <th scope="col">联系人</th>
            <th scope="col">备注</th>
            <th scope="col">状态</th>
            <th scope="col"><span class="sr-only">操作</span></th>
          </tr>
        </thead>
        <tbody>
          <tr v-for="p in parties" :key="p.id">
            <td>{{ kindLabel[p.kind] }}</td>
            <td class="md-strong">{{ p.name }}</td>
            <td>{{ p.shortName || "—" }}</td>
            <td>{{ p.taxNo || "—" }}</td>
            <td>{{ p.contact || "—" }}</td>
            <td>{{ p.remark || "—" }}</td>
            <td>
              <span class="tag" :class="p.status === 'active' ? 'tag-success' : 'tag-muted'">{{
                p.status === "active" ? "在用" : "已停用"
              }}</span>
            </td>
            <td class="md-row-actions">
              <button class="btn btn-sm" type="button" @click="startEditParty(p)">编辑</button>
              <button class="btn btn-sm" type="button" :disabled="busy" @click="toggleParty(p)">
                {{ p.status === "active" ? "停用" : "启用" }}
              </button>
            </td>
          </tr>
        </tbody>
      </table>
      <p v-else-if="!loading" class="wb-empty md-empty">
        还没有往来对象，先新建一个客户或供应商。
        <button class="btn btn-sm" type="button" @click="startCreateParty('customer')">
          <FluentIcon name="plus" :size="14" />
          <span>新建客户</span>
        </button>
        <button class="btn btn-sm" type="button" @click="startCreateParty('supplier')">
          <FluentIcon name="plus" :size="14" />
          <span>新建供应商</span>
        </button>
      </p>
    </section>

    <!-- ===== 项目 ===== -->
    <section class="data-panel md-panel" aria-label="项目">
      <div class="md-panel-head">
        <h3>
          项目<span class="md-count">{{ projects.length }}</span>
        </h3>
        <div class="md-actions">
          <button class="btn btn-sm" type="button" @click="startCreateProject()">
            <FluentIcon name="plus" :size="14" />
            <span>新建项目</span>
          </button>
        </div>
      </div>

      <form v-if="projectForm" class="md-form" @submit.prevent="saveProject()">
        <label class="md-field">
          <span>客户<span class="md-req">必填</span></span>
          <select v-model="projectForm.customerKey" class="input" required>
            <option value="">请选择客户</option>
            <option v-for="p in activeParties" :key="p.id" :value="String(p.id)">
              {{ p.name }}
            </option>
          </select>
        </label>
        <label class="md-field">
          <span>项目名称<span class="md-req">必填</span></span>
          <input
            v-model="projectForm.name"
            class="input"
            required
            placeholder="如：张帅-585kW-自投电站"
          />
          <span class="md-note" data-dup-hint>重名不阻止创建，但会进每周巡检报警</span>
        </label>
        <label class="md-field">
          <span>业务类型</span>
          <input v-model="projectForm.bizType" class="input" placeholder="自投 / 工商业安装 …" />
        </label>
        <label class="md-field">
          <span>装机容量（kW）</span>
          <input v-model="projectForm.capacityKwText" class="input" inputmode="decimal" />
        </label>
        <label class="md-field">
          <span>组件规格</span>
          <input v-model="projectForm.moduleSpec" class="input" placeholder="如 550W" />
        </label>
        <label class="md-field">
          <span>签约日期</span>
          <input v-model="projectForm.signDate" class="input" type="date" />
        </label>
        <label class="md-field md-field-wide">
          <span>备注</span>
          <input v-model="projectForm.remark" class="input" />
        </label>
        <div class="md-form-actions">
          <button class="btn btn-primary btn-sm" type="submit" :disabled="busy">
            {{ busy ? "保存中…" : "保存" }}
          </button>
          <button class="btn btn-sm" type="button" @click="projectForm = null">取消</button>
        </div>
      </form>

      <!-- 九项资料：只写 project_master_update 那套列，保存时只发改动过的键 -->
      <form v-if="p3Form" class="md-form" aria-label="项目九项资料" @submit.prevent="saveP3()">
        <p class="md-note md-field-wide" data-p3-head>
          项目九项资料 · {{ p3Form.name }}（{{
            p3Form.code || p3Form.id
          }}）：只提交改过的项；把某项清空会明确发送空串，未触碰的字段保持原值。
        </p>
        <label class="md-field">
          <span>合同编号</span>
          <input v-model="p3Form.contractNo" class="input" data-p3="contract-no" />
        </label>
        <label class="md-field">
          <span>付款条件</span>
          <input
            v-model="p3Form.paymentTerms"
            class="input"
            data-p3="payment-terms"
            placeholder="自由文本，不解析（如：预付 30%、货到 60%）"
          />
        </label>
        <label class="md-field">
          <span>投资比例（%）</span>
          <input
            v-model="p3Form.investRatioText"
            class="input"
            data-p3="invest-ratio"
            inputmode="decimal"
            placeholder="0–100；独资填 100"
          />
        </label>
        <label class="md-field">
          <span>并网日期</span>
          <!--
            用 text 而不是原生 date：原生 date 控件吐出的值一律零填充，拦不到「粘贴 / 旧值 / 手输
            2026-3-1」这类，而口径要求前端也自检 4-2-2；形状与真日历两道校验见 isRealDate()。
          -->
          <input
            v-model="p3Form.gridDate"
            class="input"
            data-p3="grid-date"
            maxlength="10"
            placeholder="YYYY-MM-DD（如 2026-03-01）"
          />
        </label>
        <label class="md-field">
          <span>业务员</span>
          <input v-model="p3Form.salesperson" class="input" data-p3="salesperson" />
        </label>
        <label class="md-field">
          <span>施工队</span>
          <input v-model="p3Form.buildTeam" class="input" data-p3="build-team" />
        </label>
        <fieldset class="md-field md-field-wide md-archive-fieldset">
          <legend>归档情况（只记「是否已完成」，文件走附件体系）</legend>
          <label>
            <input v-model="p3Form.archiveContract" type="checkbox" data-p3="archive-contract" />
            <span>合同已归档</span>
          </label>
          <label>
            <input
              v-model="p3Form.archiveAcceptance"
              type="checkbox"
              data-p3="archive-acceptance"
            />
            <span>验收单已归档</span>
          </label>
          <label>
            <input v-model="p3Form.archiveInvoice" type="checkbox" data-p3="archive-invoice" />
            <span>发票已归档</span>
          </label>
        </fieldset>
        <p v-if="p3Error" class="md-error" data-p3-error>{{ p3Error }}</p>
        <div class="md-form-actions">
          <button class="btn btn-primary btn-sm" type="submit" :disabled="busy">
            {{ busy ? "保存中…" : "保存九项" }}
          </button>
          <button class="btn btn-sm" type="button" @click="p3Form = null">取消</button>
        </div>
      </form>

      <table v-if="projects.length" class="md-table">
        <thead>
          <tr>
            <th scope="col">项目名称</th>
            <th scope="col">客户</th>
            <th scope="col">业务类型</th>
            <th scope="col">装机容量</th>
            <th scope="col">组件规格</th>
            <th scope="col">签约日期</th>
            <th scope="col">状态</th>
            <th scope="col"><span class="sr-only">操作</span></th>
          </tr>
        </thead>
        <tbody>
          <tr v-for="p in projects" :key="p.id">
            <td class="md-strong">{{ p.name }}</td>
            <td>{{ customerLabel(p.customerKey) }}</td>
            <td>{{ p.bizType || "—" }}</td>
            <td>{{ p.capacityKw === null ? "—" : `${p.capacityKw} kW` }}</td>
            <td>{{ p.moduleSpec || "—" }}</td>
            <td>{{ p.signDate || "—" }}</td>
            <td>
              <span class="tag" :class="p.status === 'active' ? 'tag-success' : 'tag-muted'">{{
                p.status === "active" ? "在用" : "已停用"
              }}</span>
            </td>
            <td class="md-row-actions">
              <button class="btn btn-sm" type="button" @click="startEditProject(p)">编辑</button>
              <button class="btn btn-sm" type="button" data-open-p3 @click="openP3(p)">九项</button>
              <button class="btn btn-sm" type="button" :disabled="busy" @click="toggleProject(p)">
                {{ p.status === "active" ? "停用" : "启用" }}
              </button>
            </td>
          </tr>
        </tbody>
      </table>
      <p v-else-if="!loading" class="wb-empty md-empty">
        还没有项目档案。
        <button class="btn btn-sm" type="button" @click="startCreateProject()">
          <FluentIcon name="plus" :size="14" />
          <span>新建项目</span>
        </button>
      </p>
    </section>
  </div>
</template>

<style scoped>
.md-toolbar {
  display: flex;
  align-items: flex-start;
  justify-content: space-between;
  gap: var(--s-2);
  flex-wrap: wrap;
  margin-bottom: var(--s-3);
}

.md-title {
  margin: 0 0 4px;
  font-size: var(--fs-title);
}

.md-empty {
  display: flex;
  align-items: center;
  justify-content: center;
  gap: 8px;
  flex-wrap: wrap;
}

.md-hint {
  margin: 0;
  color: var(--text-3);
  font-size: var(--fs-caption);
}

.md-switch {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  font-size: var(--fs-caption);
  color: var(--text-3);
}

.md-panel {
  margin-bottom: var(--s-3);
  padding: var(--s-3);
}

.md-panel-head {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: var(--s-2);
  flex-wrap: wrap;
  margin-bottom: var(--s-2);
}

.md-panel-head h3 {
  margin: 0;
  font-size: var(--fs-body);
}

.md-count {
  margin-left: 6px;
  color: var(--text-3);
  font-size: var(--fs-caption);
}

.md-actions {
  display: flex;
  gap: var(--s-1);
  flex-wrap: wrap;
}

.md-form {
  display: grid;
  grid-template-columns: repeat(auto-fit, minmax(180px, 1fr));
  gap: var(--s-2);
  padding: var(--s-2);
  margin-bottom: var(--s-2);
  border: 1px dashed var(--accent-soft);
  border-radius: var(--radius-control);
  background: var(--bg-card);
}

.md-field {
  display: flex;
  flex-direction: column;
  gap: 4px;
  font-size: var(--fs-caption);
  color: var(--text-3);
}

.md-field-wide {
  grid-column: 1 / -1;
}

/* 表单里的口头约定（不代替后端校验） */
.md-note {
  color: var(--text-3);
  font-size: var(--fs-caption);
}

.md-req {
  margin-left: 6px;
  color: var(--warning);
}

.md-form-actions {
  grid-column: 1 / -1;
  display: flex;
  gap: var(--s-1);
}

.md-table {
  width: 100%;
  border-collapse: collapse;
  font-size: var(--fs-caption);
}

.md-table th,
.md-table td {
  padding: 6px 8px;
  text-align: left;
  border-bottom: 1px solid var(--stroke);
  white-space: nowrap;
}

.md-table th {
  color: var(--text-3);
  font-weight: 500;
}

.md-strong {
  color: var(--text);
  font-weight: 500;
}

.md-row-actions {
  display: flex;
  gap: 4px;
  justify-content: flex-end;
}
</style>
