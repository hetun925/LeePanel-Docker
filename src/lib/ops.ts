import { redactSensitiveText, type AiInvoke } from './aiTerminal'

export const OPS_TOOLS = ['ops_capabilities', 'ops_plan', 'ops_plan_status', 'ops_cancel_plan'] as const
export type OpsTool = typeof OPS_TOOLS[number]
export type OpsRisk = 'medium' | 'high'
export interface OpsGrantInput {
  tokenId: string
  serverId: string
  tools: string[]
  operations: string[]
  riskCeiling: OpsRisk
  expiresAt: number
  allowPlan: boolean
}
export interface OpsGrant extends OpsGrantInput { identity: Record<string, unknown>; revision: number }
export interface OpsPlan {
  id: string
  tokenId: string
  tokenName: string
  serverId: string
  serverName: string
  identity: Record<string, unknown>
  operation: string
  operationVersion: number
  parameters: unknown
  risk: OpsRisk
  precheck: unknown
  steps: string[]
  impact: string
  privileged: boolean
  estimatedSeconds: number
  rollback: string
  createdAt: number
  expiresAt: number
  hash: string
  status: string
  approvedBy: string | null
  startedAt: number | null
  finishedAt: number | null
  progress: string
  stdout: string
  stderr: string
  exitCode: number | null
  rollbackStatus: string
  uncertain: boolean
}
export interface OpsOverview {
  enabled: boolean
  grantsRevision: number
  grants: OpsGrant[]
  plans: OpsPlan[]
  counts: { pending: number; executing: number; succeeded: number; failed: number }
  operations: string[]
}

function object(value: unknown): Record<string, unknown> {
  if (!value || typeof value !== 'object' || Array.isArray(value)) throw new Error('Invalid management response')
  return value as Record<string, unknown>
}
function text(value: unknown): string {
  if (typeof value !== 'string') throw new Error('Invalid management text')
  return value
}
function integer(value: unknown): number {
  if (typeof value !== 'number' || !Number.isSafeInteger(value)) throw new Error('Invalid management number')
  return value
}
function strings(value: unknown): string[] {
  if (!Array.isArray(value) || !value.every(item => typeof item === 'string')) throw new Error('Invalid management list')
  return value
}
function risk(value: unknown): OpsRisk {
  if (value !== 'medium' && value !== 'high') throw new Error('Unknown management risk')
  return value
}
function bool(value: unknown): boolean {
  if (typeof value !== 'boolean') throw new Error('Invalid management flag')
  return value
}
const nullableTime = (value: unknown) => value == null ? null : integer(value)

export function parseOpsPlan(raw: unknown, expectedId?: string): OpsPlan {
  const item = object(raw)
  const id = text(item.id)
  if (!id || (expectedId && id !== expectedId) || !text(item.hash)) throw new Error('Plan identity does not match the requested plan')
  return {
    id, tokenId: text(item.tokenId), tokenName: text(item.tokenName), serverId: text(item.serverId), serverName: text(item.serverName),
    identity: object(item.identity), operation: text(item.operation), operationVersion: integer(item.operationVersion), parameters: item.parameters,
    risk: risk(item.risk), precheck: item.precheck, steps: strings(item.steps), impact: text(item.impact), privileged: bool(item.privileged),
    estimatedSeconds: integer(item.estimatedSeconds), rollback: text(item.rollback), createdAt: integer(item.createdAt), expiresAt: integer(item.expiresAt),
    hash: text(item.hash), status: text(item.status), approvedBy: item.approvedBy == null ? null : text(item.approvedBy),
    startedAt: nullableTime(item.startedAt), finishedAt: nullableTime(item.finishedAt), progress: text(item.progress), stdout: text(item.stdout),
    stderr: text(item.stderr), exitCode: nullableTime(item.exitCode), rollbackStatus: text(item.rollbackStatus), uncertain: bool(item.uncertain),
  }
}

export function parseOpsOverview(raw: unknown): OpsOverview {
  const item = object(raw)
  const counts = object(item.counts)
  if (!Array.isArray(item.grants) || !Array.isArray(item.plans)) throw new Error('Invalid management overview')
  return {
    enabled: bool(item.enabled), grantsRevision: integer(item.grantsRevision), operations: strings(item.operations),
    grants: item.grants.map(rawGrant => {
      const grant = object(rawGrant)
      return { tokenId: text(grant.tokenId), serverId: text(grant.serverId), tools: strings(grant.tools), operations: strings(grant.operations),
        riskCeiling: risk(grant.riskCeiling), expiresAt: integer(grant.expiresAt), allowPlan: bool(grant.allowPlan),
        identity: object(grant.identity), revision: integer(grant.revision) }
    }),
    plans: item.plans.map(plan => parseOpsPlan(plan)),
    counts: { pending: integer(counts.pending), executing: integer(counts.executing), succeeded: integer(counts.succeeded), failed: integer(counts.failed) },
  }
}

export const grantInput = ({ tokenId, serverId, tools, operations, riskCeiling, expiresAt, allowPlan }: OpsGrantInput): OpsGrantInput =>
  ({ tokenId, serverId, tools, operations, riskCeiling, expiresAt, allowPlan })
export const safeOpsText = (value: unknown): string => redactSensitiveText(typeof value === 'string' ? value : JSON.stringify(value, null, 2) ?? '')
export const opsTime = (value: number | null): string => value == null ? '—' : new Date(value * 1000).toLocaleString()
export const isPendingPlan = (plan: OpsPlan): boolean => plan.status === 'pending_approval' && plan.expiresAt > Math.floor(Date.now() / 1000)
export const fetchOpsOverview = async (call: AiInvoke): Promise<OpsOverview> => parseOpsOverview(await call('ops_overview'))
export const fetchOpsPlan = async (call: AiInvoke, planId: string): Promise<OpsPlan> => parseOpsPlan(await call('ops_plan_get', { planId }), planId)

export const operationLabels: Record<string, [string, string]> = {
  'package.install': ['安装软件包', 'Install packages'], 'package.refresh': ['刷新软件源索引', 'Refresh package indexes'],
  'docker.install': ['安装 Docker', 'Install Docker'], 'firewall.rule.add': ['添加防火墙允许规则', 'Add firewall allow rule'],
  'firewall.enable': ['启用防火墙', 'Enable firewall'], 'service.restart': ['重启服务', 'Restart service'],
  'service.reload': ['重新加载服务', 'Reload service'],
}
export const statusLabels: Record<string, [string, string]> = {
  pending_approval: ['待审批', 'Awaiting approval'], approved: ['已批准', 'Approved'], executing: ['执行中', 'Executing'],
  succeeded: ['成功', 'Succeeded'], failed: ['失败', 'Failed'], rejected: ['已拒绝', 'Rejected'], expired: ['已过期', 'Expired'],
  canceled: ['已取消', 'Canceled'], rollback_pending: ['等待回滚', 'Rollback pending'], rolled_back: ['已回滚', 'Rolled back'],
}
