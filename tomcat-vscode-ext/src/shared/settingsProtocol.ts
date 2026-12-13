import type {
  ConnectorConfigPaths,
  ConnectorConnectionIdentity,
  ConnectorInput,
  ConnectorProject,
  ConnectorToolFilter,
  ConnectorToolView,
  ConnectorView,
} from "./connectorsProtocol";

import { THINKING_LEVELS } from './thinkingLevels';
import type { LimitDefaults, RemoteModelView, AuxiliaryRole } from '../serveClient/wire';
import { isChildRole } from './backgroundTasks';
import { isSpeed, type Speed } from "./modelSpeed";
import { isLanguagePreference, type LanguagePreference } from "./i18n";
export type SubagentRole = import('./backgroundTasks').ChildTask['type'];
export type SettingsRoute = "general" | "models" | "connectors" | "tools" | "subagents";
export type { SearchBackendView, WebSearchSettingsPayload } from "../serveClient/wire";

export interface SettingsModelCapabilities {
  files: boolean;
  reasoning: boolean;
  tools: boolean;
  vision: boolean;
}

export type SettingsModelSource = import("../serveClient/wire").ModelSource;
export type SettingsKeySource = import("../serveClient/wire").KeySource;
export type SettingsRemoteModelsFailure = "auth" | "format" | "network" | "timeout" | "unsupported" | "unknown";

export interface SettingsModelView {
  selectedContextWindow?: number | null;
  contextWindowExplicit?: boolean;
  defaultContextWindow?: number | null;
  defaultContextWindowOptions?: number[];
  defaultMaxOutputTokens?: number | null;
  contextWindowOverridden?: boolean;
  outputOverridden?: boolean;
  optionsOverridden?: boolean;
  useGlobalOutputReserve?: boolean;
  api: string;
  apiKeyEnv: string;
  baseUrl?: string | null;
  capabilities: SettingsModelCapabilities;
  contextWindow?: number | null;
  contextWindowOptions?: number[] | null;
  description?: string | null;
  id: string;
  keyPresent: boolean;
  keySource?: SettingsKeySource | null;
  maxOutputTokens?: number | null;
  modelName?: string | null;
  provider: string;
  source: SettingsModelSource;
  supportedReasoningLevels?: string[] | null;
  supportedSpeeds?: Speed[] | null;
  thinkingFormat?: string | null;
}

export interface SettingsModelInput {
  useGlobalOutputReserve?: boolean;
  api: string;
  apiKeyEnv?: string | null;
  baseUrl?: string | null;
  capabilities: SettingsModelCapabilities;
  contextWindow?: number | null;
  contextWindowOptions?: number[] | null;
  description?: string | null;
  id: string;
  maxOutputTokens?: number | null;
  modelName?: string | null;
  provider: string;
  supportedReasoningLevels?: string[] | null;
  supportedSpeeds?: Speed[] | null;
  thinkingFormat?: string | null;
}

export interface SettingsProviderKeyView {
  envName: string;
  keyPresent: boolean;
  modelIds: string[];
  provider: string;
}

export interface SettingsProviderKeyInput {
  envName: string;
  value: string;
}

export interface SettingsModelRemovalReceipt {
  modelId: string;
  success: boolean;
  warnings: string[];
}

export interface SettingsRemoteModelsReceipt {
  capacity?: RemoteModelView | null;
  requestId: string;
  models?: string[];
  failure?: SettingsRemoteModelsFailure;
}

export interface SettingsCapabilities {
  updateAuxiliarySettings?: boolean;
  listRemoteModelsCapacity?: boolean;
  setDefaultModel?: boolean;
  setDefaultModelIfUnset?: boolean;
  setUtilityModel?: boolean;
  updateSubagentSettings?: boolean;
  setUiLanguage?: boolean;
  webSearchSettings?: boolean;
  listModels: boolean;
  listProviderKeys: boolean;
  listRemoteModels?: boolean;
  removeModel: boolean;
  removeProvider?: boolean;
  setProviderKey: boolean;
  upsertModel: boolean;
  upsertModels?: boolean;
  connectorCapabilities?: SettingsConnectorCapabilities;
}

export interface SettingsConnectorCapabilities {
  list: boolean;
  listTools: boolean;
  add: boolean;
  remove: boolean;
  reload: boolean;
  trustProject: boolean;
  filter: boolean;
  toggle: boolean;
  login: boolean;
}

export interface SettingsConnectorReceipt {
  requestId: string;
  configSaved: boolean;
  connectionStarted: boolean;
  error?: string | null;
  name?: string | null;
}

/** One latest click per source, not a second copy of backend connection state. */
export interface SettingsConnectorReloadReceipt {
  requestId: string;
  configKey: string;
  phase: "pending" | "accepted" | "succeeded" | "failed" | "unknown";
  generation?: string;
  message?: string;
  reason?: "superseded" | "removed" | "rejected" | "connection-lost" | "timeout" | "incompatible";
}
/** One durable setting result per source tool; it is not a second tool catalog. */
export interface SettingsConnectorToolToggleReceipt {
  requestId: string;
  configKey: string;
  rawName: string;
  enabled: boolean;
  configSaved?: boolean;
  runtimeApplied?: boolean;
  error?: string | null;
}


export interface SettingsStateSnapshot {
  limitDefaults?: LimitDefaults;
  compactionModelId?: string;
  compactionThinkingLevel?: string | null;
  utilityThinkingLevel?: string | null;
  subagentThinkingLevels?: Partial<Record<SubagentRole, string | null>>;
  lockedModelKeys?: string[];
  roleSaving?: boolean;
  /** Effective default model; undefined for CLIs that do not report it. */
  defaultModelId?: string;
  /** Configured utility model; undefined for CLIs that do not report it. */
  utilityModelId?: string;
  subagentModels?: Partial<Record<SubagentRole,string>>;
  workerThinkingLevel?: string | null;
  workerLimits?: import('../serveClient/wire').WorkerLimits;
  workerLimitsSaving?: boolean;
  planReviewerModelLocked?: boolean;
  focusRole?: {role:SubagentRole; revision:number};
  modelSaveReceipt?: { requestId: string; success: boolean };
  remoteModelsReceipt?: SettingsRemoteModelsReceipt | null;
  locale?: import("./i18n").Locale;
  uiPreferences?: import("./i18n").UiPreferences | null;
  languageStatus?: "saving" | "saved" | "failed";
  hostLocale?: import("./i18n").Locale;
  capabilities: SettingsCapabilities;
  error?: string | null;
  expectedCliVersion?: string | null;
  extensionVersion?: string | null;
  models: SettingsModelView[];
  modelRemovalReceipt?: SettingsModelRemovalReceipt | null;
  providerKeys: SettingsProviderKeyView[];
  connectors?: ConnectorView[];
  connectorConfigPaths?: ConnectorConfigPaths;
  connectorProject?: ConnectorProject | null;
  connectorTrustPending?: boolean;
  connectorCapabilities?: SettingsConnectorCapabilities;
  connectorTools?: ConnectorToolView[];
  connectorReceipt?: SettingsConnectorReceipt | null;
  connectorLogin?: { configKey: string; requestId: string; phase: "authorizing" | "settled" } | null;
  connectorReloads?: Record<string, SettingsConnectorReloadReceipt>;
  connectorToolToggles?: Record<string, SettingsConnectorToolToggleReceipt>;
  connectorToolsIdentity?: ConnectorConnectionIdentity | null;


  selectedConnector?: string | null;
  webSearch?: import("../serveClient/wire").WebSearchSettingsPayload;
  webSearchReceipt?: { requestId: string; phase: "saving" | "saved" | "failed" };
  ready: boolean;
  route: SettingsRoute;
  serverVersion?: string | null;
  status?: string | null;
  warnings?: string[] | null;
}

export type SettingsHostFrame = {
  channel: "state";
  content: SettingsStateSnapshot;
  messageId: string;
};

export type SettingsIntent =
  | {messageId:string; type:'updateAuxiliarySettings'; data:{role:AuxiliaryRole;model?:string|null;thinkingLevel?:string|null}}
  | {messageId:string; type:'updateSubagentSettings'; data:{role:SubagentRole;model?:string|null;thinkingLevel?:string|null;maxPerSession?:number;maxTotal?:number}}
  | { messageId: string; type: "setWebSearchRouting"; data: { backends: string[] } }
  | { messageId: string; type: "clearSearchKey"; data: { backendId: string } }
  | { messageId: string; type: "saveSearchKey"; data: { backendId: string; value: string } }
  | { messageId: string; type: "viewConnectionLogs" }
  | { messageId: string; type: "setUiLanguage"; data: { language: LanguagePreference } }
  | {
      messageId: string;
      type: "settings.ready";
      data?: {
        route?: SettingsRoute | null;
      };
    }
  | {
      messageId: string;
      type: "listModels";
    }
  | {
      messageId: string;
      type: "listProviderKeys";
    }
  | {
      messageId: string;
      type: "upsertModel";
      data: {
        model: SettingsModelInput;
        providerKey?: SettingsProviderKeyInput;
        setAsDefault?: boolean;
      };
    }
  | {
      messageId: string;
      type: "upsertModels";
      data: {
        models: SettingsModelInput[];
        providerKey?: SettingsProviderKeyInput;
        /** First model of this save; set only while no default exists unless `setAsDefault`. */
        defaultModelId?: string;
        setAsDefault?: boolean;
      };
    }
  | {
      messageId: string;
      type: "listRemoteModels";
      data: { modelId: string } | {
        api: string;
        apiKey?: string;
        apiKeyEnv?: string;
        baseUrl: string;
      };
    }
  | {
      messageId: string;
      type: "removeModel";
      data: {
        modelId: string;
      };
    }
  | {
      messageId: string;
      type: "removeProvider";
      data: {
        keyEnv: string;
      };
    }
  | {
      messageId: string;
      type: "setDefaultModel";
      data: { modelId: string };
    }
  | {
      messageId: string;
      type: "setUtilityModel";
      data: {
        modelId: string;
      };
    }
  | {
      messageId: string;
      type: "setProviderKey";
      data: {
        envName: string;
        value: string;
        defaultModelId?: string;
      };
    }
  | {
      messageId: string;
      type: "listConnectors" | "reloadConnectors";
    }
  | {
      messageId: string;
      type: "listConnectorTools" | "reloadConnector" | "removeConnector" | "loginConnector" | "logoutConnector" | "cancelLoginConnector";
      data: { name: string; configKey: string };
    }
  | {
      messageId: string;
      type: "trustProject";
      data: { projectRoot: string };
    }
  | {
      messageId: string;
      type: "addConnector";
      data: { connector: ConnectorInput; trustProject?: true };
    }
  | {
      messageId: string;
      type: "setConnectorToolFilter";
      data: { name: string; configKey: string; filter: ConnectorToolFilter };
    }
  | {
      messageId: string;
      type: "setConnectorToolEnabled";
      data: { name: string; configKey: string; rawName: string; enabled: boolean };
    }
  | {
      messageId: string;
      type: "openConnectorConfig";
      data: { configKey?: string; scope?: "global" | "workspace" };
    };

export interface VsCodeApiLike<TMessage = unknown> {
  postMessage(message: TMessage): void;
  setState?(state: unknown): void;
}

export function acquireVsCodeApiLike<TMessage = unknown>(): VsCodeApiLike<TMessage> {
  const acquire = (globalThis as typeof globalThis & {
    acquireVsCodeApi?: () => VsCodeApiLike<TMessage>;
  }).acquireVsCodeApi;
  return acquire?.() ?? {
    postMessage() {},
    setState() {},
  };
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null;
}

function isSettingsRoute(value: unknown): value is SettingsRoute {
  return value === "subagents" || value === "general" || value === "models" || value === "connectors" || value === "tools";
}

function isSettingsModelCapabilities(value: unknown): value is SettingsModelCapabilities {
  return (
    isRecord(value) &&
    typeof value.files === "boolean" &&
    typeof value.reasoning === "boolean" &&
    typeof value.tools === "boolean" &&
    typeof value.vision === "boolean"
  );
}

function isStringArray(value: unknown): value is string[] {
  return Array.isArray(value) && value.every((entry) => typeof entry === "string");
}

function isSettingsModelInput(value: unknown): value is SettingsModelInput {
  return (
    isRecord(value) &&
    typeof value.api === "string" &&
    (value.apiKeyEnv === undefined || value.apiKeyEnv === null || typeof value.apiKeyEnv === "string") &&
    (value.baseUrl === undefined || value.baseUrl === null || typeof value.baseUrl === "string") &&
    isSettingsModelCapabilities(value.capabilities) &&
    (value.contextWindow === undefined ||
      value.contextWindow === null ||
      isPositiveU32(value.contextWindow)) &&
    (value.contextWindowOptions === undefined ||
      value.contextWindowOptions === null ||
      (Array.isArray(value.contextWindowOptions) &&
        value.contextWindowOptions.every(isPositiveU32))) &&
    (value.description === undefined || value.description === null || typeof value.description === "string") &&
    typeof value.id === "string" &&
    (value.maxOutputTokens === undefined ||
      value.maxOutputTokens === null ||
      isPositiveU32(value.maxOutputTokens)) &&
    (value.useGlobalOutputReserve === undefined ||
      (value.useGlobalOutputReserve === false && isPositiveU32(value.maxOutputTokens)) ||
      (value.useGlobalOutputReserve === true && value.maxOutputTokens == null)) &&
    (value.modelName === undefined || value.modelName === null || typeof value.modelName === "string") &&
    typeof value.provider === "string" &&
    (value.supportedReasoningLevels === undefined ||
      value.supportedReasoningLevels === null ||
      isStringArray(value.supportedReasoningLevels)) &&
    (value.supportedSpeeds === undefined || value.supportedSpeeds === null ||
      (Array.isArray(value.supportedSpeeds) && value.supportedSpeeds.every(isSpeed))) &&
    (value.thinkingFormat === undefined ||
      value.thinkingFormat === null ||
      typeof value.thinkingFormat === "string")
  );
}

function isOptionalString(value: unknown): value is string | undefined {
  return value === undefined || typeof value === "string";
}

function isSettingsProviderKeyInput(value: unknown): value is SettingsProviderKeyInput {
  return isRecord(value) && typeof value.envName === "string" && typeof value.value === "string";
}

export const isWorkerLimit = isPositiveU32;
export function isPositiveU32(value: unknown): value is number {
  return typeof value === 'number' && Number.isInteger(value) && value > 0 && value <= 0xffffffff;
}

export function isSettingsIntent(value: unknown): value is SettingsIntent {
  if (!isRecord(value) || typeof value.messageId !== "string" || typeof value.type !== "string") {
    return false;
  }
  switch (value.type) {
    case 'updateAuxiliarySettings':
    case 'updateSubagentSettings':
      return isRecord(value.data) && (value.type === 'updateAuxiliarySettings'
        ? value.data.role === 'utility' || value.data.role === 'compaction' : isChildRole(value.data.role))
        && Object.keys(value.data).every(key => ['role','model','thinkingLevel','maxPerSession','maxTotal'].includes(key))
        && (value.data.model !== undefined || value.data.thinkingLevel !== undefined || value.data.maxPerSession !== undefined || value.data.maxTotal !== undefined)
        && (value.data.maxPerSession === undefined || (value.data.role === 'worker' && isWorkerLimit(value.data.maxPerSession)))
        && (value.data.maxTotal === undefined || (value.data.role === 'worker' && isWorkerLimit(value.data.maxTotal)))
        && (value.data.model == null || (typeof value.data.model === 'string' && !!value.data.model.trim()))
        && (value.data.thinkingLevel == null || (typeof value.data.thinkingLevel === 'string' && (THINKING_LEVELS as readonly string[]).includes(value.data.thinkingLevel)));
    case "setUiLanguage":
      return isRecord(value.data) && isLanguagePreference(value.data.language);
    case "settings.ready":
      return (
        value.data === undefined ||
        (isRecord(value.data) &&
          (value.data.route === undefined || value.data.route === null || isSettingsRoute(value.data.route)))
      );
    case "viewConnectionLogs":
    case "listModels":
    case "listProviderKeys":
      return true;
    case "upsertModel":
      return (
        isRecord(value.data) &&
        isSettingsModelInput(value.data.model) &&
        (value.data.setAsDefault === undefined || typeof value.data.setAsDefault === "boolean") &&
        (value.data.providerKey === undefined || isSettingsProviderKeyInput(value.data.providerKey))
      );
    case "upsertModels":
      return (
        isRecord(value.data) &&
        Array.isArray(value.data.models) &&
        value.data.models.every(model => isSettingsModelInput(model) && model.useGlobalOutputReserve === undefined) &&
        isOptionalString(value.data.defaultModelId) &&
        (value.data.setAsDefault === undefined || typeof value.data.setAsDefault === "boolean") &&
        (value.data.providerKey === undefined || isSettingsProviderKeyInput(value.data.providerKey))
      );
    case "listRemoteModels":
      if (isRecord(value.data) && 'modelId' in value.data) {
        return Object.keys(value.data).length === 1 && typeof value.data.modelId === 'string' && !!value.data.modelId.trim();
      }
      return (
        isRecord(value.data) &&
        typeof value.data.api === "string" &&
        typeof value.data.baseUrl === "string" &&
        isOptionalString(value.data.apiKey) &&
        isOptionalString(value.data.apiKeyEnv)
      );
    case "removeProvider":
      return isRecord(value.data) && typeof value.data.keyEnv === "string" && value.data.keyEnv.length > 0;
    case "removeModel":
    case "setDefaultModel":
    case "setUtilityModel":
      return isRecord(value.data) && typeof value.data.modelId === "string";
    case "setProviderKey":
      return (
        isRecord(value.data) &&
        typeof value.data.envName === "string" &&
        typeof value.data.value === "string" &&
        isOptionalString(value.data.defaultModelId)
      );
    case "setWebSearchRouting":
      return isRecord(value.data) && isStringArray(value.data.backends) && value.data.backends.length > 0;
    case "clearSearchKey":
      return isRecord(value.data) && typeof value.data.backendId === "string";
    case "saveSearchKey":
      return isRecord(value.data) && typeof value.data.backendId === "string" && typeof value.data.value === "string";
    case "listConnectors":
    case "reloadConnectors":
      return true;
    case "listConnectorTools":
    case "reloadConnector":
    case "removeConnector":
    case "loginConnector":
    case "logoutConnector":
    case "cancelLoginConnector":
      return isRecord(value.data) && typeof value.data.name === "string" && typeof value.data.configKey === "string";
    case "trustProject":
      return isRecord(value.data) && typeof value.data.projectRoot === "string" && value.data.projectRoot.length > 0;
    case "addConnector":
      return isRecord(value.data) && isRecord(value.data.connector) && typeof value.data.connector.name === "string"
        && (value.data.trustProject === undefined || value.data.trustProject === true);
    case "setConnectorToolFilter":
      return isRecord(value.data) && typeof value.data.name === "string" && typeof value.data.configKey === "string" && isRecord(value.data.filter);    case "setConnectorToolEnabled":
      return isRecord(value.data) && typeof value.data.name === "string" && typeof value.data.configKey === "string"
        && typeof value.data.rawName === "string" && typeof value.data.enabled === "boolean";

    case "openConnectorConfig":
      return (
        isRecord(value.data) &&
        (typeof value.data.configKey === "string" ||
          value.data.scope === "global" ||
          value.data.scope === "workspace")
      );

    default:
      return false;
  }
}
