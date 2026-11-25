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

const activeParties = computed(() => parties.value.filter((p) => p.status === "active"));

const kindLabel: Record<Kind, string> = { customer: "客户", supplier: "供应商" };

onMounted(() => {
  void loadAll();
});
</script>

<template>
  <div class="page page--wide">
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
