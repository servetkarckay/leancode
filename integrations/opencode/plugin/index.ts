/**
 * LeanCode for OpenCode 2.x.
 *
 * The Rust binary (`leancode hook`) owns the mechanism: per-session terse voice
 * modes and recoverable tool-output trimming. This plugin only translates
 * OpenCode hooks and events into the dispatcher's JSON protocol and applies
 * its answers:
 *
 *   session.hook("prompt")       -> UserPromptSubmit  parses /leancode and natural-language mode changes
 *   session.hook("context")      -> Context           appends the active mode rules to the system context
 *   tool.hook("execute.after")   -> PostToolUse       replaces a large tool output with a smaller recoverable form
 *   event session.created        -> child sessions never change the user's mode
 *   event session.deleted        -> SessionEnd        clears per-session mode state
 *
 * Every hook fails open: a missing, slow or broken binary answers "no change".
 */
import { spawn, spawnSync } from "node:child_process"
import { homedir } from "node:os"
import { join, resolve } from "node:path"

const HOOK_TIMEOUT_MS = 20_000
const RETRIEVE_TIMEOUT_MS = 60_000

const truthy = (v: string | undefined) =>
  ["1", "true", "yes", "on"].includes((v ?? "").trim().toLowerCase())
const disabled = () => truthy(process.env.LEANCODE_DISABLE)

const binary = () =>
  process.env.LEANCODE_BIN?.trim() ||
  join(homedir(), ".config", "opencode", "bin", "leancode")

const stateRoot = () =>
  resolve(process.env.LEANCODE_HOME || join(homedir(), ".leancode"))

function hook(payload: Record<string, unknown>): Promise<any> {
  if (disabled()) return Promise.resolve({})
  return new Promise((done) => {
    let out = ""
    let child: ReturnType<typeof spawn>
    try {
      child = spawn(binary(), ["hook", "--host", "opencode"], {
        env: process.env,
        windowsHide: true,
        stdio: ["pipe", "pipe", "ignore"],
      })
    } catch {
      done({})
      return
    }
    let settled = false
    const finish = (value: any) => {
      if (settled) return
      settled = true
      clearTimeout(timer)
      done(value)
    }
    const timer = setTimeout(() => {
      try {
        child.kill("SIGKILL")
      } catch {
        /* ignore */
      }
      finish({})
    }, HOOK_TIMEOUT_MS)
    ;(timer as unknown as { unref?: () => void }).unref?.()
    child.stdout?.setEncoding("utf8")
    child.stdout?.on("data", (d: string) => (out += d))
    child.on("error", () => finish({}))
    child.on("close", () => {
      try {
        const lines = out.trim().split("\n")
        finish(JSON.parse(lines[lines.length - 1] || "{}") ?? {})
      } catch {
        finish({})
      }
    })
    child.stdin?.on("error", () => {})
    try {
      child.stdin?.end(JSON.stringify(payload))
    } catch {
      finish({})
    }
  })
}

const textOf = (content: any): string => {
  if (typeof content === "string") return content
  if (Array.isArray(content)) {
    return content
      .map((c: any) => (typeof c === "string" ? c : c?.text ?? ""))
      .filter(Boolean)
      .join("\n")
  }
  if (content && typeof content === "object" && typeof content.text === "string") {
    return content.text
  }
  return ""
}

function deliverOutput(e: any, ok: boolean, result: any, text: string): boolean {
  if (!ok) return false
  if (typeof result === "string") {
    e.result = text
    return true
  }
  if (!result || typeof result !== "object") return false
  if (typeof result.content === "string") {
    result.content = text
    return true
  }
  if (Array.isArray(result.content)) {
    const hasStructured = result.content.some(
      (part: any) => part && typeof part === "object" && part.type !== "text",
    )
    if (!hasStructured) {
      result.content = [{ type: "text", text }]
      return true
    }
  }
  if (typeof result.output === "string") {
    result.output = text
    return true
  }
  if (result.content === undefined) {
    result.content = text
    return true
  }
  return false
}

function runRetrieve(handle: string): { ok: boolean; content: string } {
  if (!/^lc1:[a-f0-9]{8,64}$/i.test(handle)) {
    return { ok: false, content: "LeanCode: invalid handle. Expected lc1:<hex> from a compression note." }
  }
  try {
    const result = spawnSync(binary(), ["retrieve", handle], {
      env: process.env,
      encoding: "utf8",
      maxBuffer: 64 * 1024 * 1024,
      timeout: RETRIEVE_TIMEOUT_MS,
      windowsHide: true,
    })
    if (result.status !== 0) {
      return {
        ok: false,
        content: `LeanCode: retrieve failed (${result.status ?? "no status"}): ${result.stderr || "unknown error"}`,
      }
    }
    return { ok: true, content: result.stdout }
  } catch (error) {
    return { ok: false, content: `LeanCode: retrieve failed: ${String(error)}` }
  }
}

async function setup(ctx: any) {
  const directory: string = ctx.location?.directory ?? ctx.location?.path ?? process.cwd()
  const started = new Set<string>()
  const children = new Set<string>()
  const manuals = new Map<string, string>()

  const base = (sessionID: string) => ({ session_id: sessionID, cwd: directory })
  const notify = (text: unknown) => {
    if (typeof text === "string" && text) console.error(text)
  }

  const setManual = (id: string, text: unknown) => {
    if (typeof text === "string" && text) manuals.set(id, text)
    else manuals.delete(id)
  }

  const start = async (id: string) => {
    if (!id || started.has(id) || disabled()) return
    started.add(id)
    const out = await hook({ ...base(id), hook_event_name: "SessionStart", source: "startup" })
    setManual(id, out?.hookSpecificOutput?.additionalContext)
    notify(out?.systemMessage)
  }

  const end = async (id: string, reason: string) => {
    if (!started.delete(id)) {
      manuals.delete(id)
      children.delete(id)
      return
    }
    manuals.delete(id)
    children.delete(id)
    await hook({ ...base(id), hook_event_name: "SessionEnd", reason, stopped_normally: true })
  }

  try {
    await ctx.session.hook("prompt", async (e: any) => {
      const id: string = e.sessionID
      if (!id || children.has(id)) return
      await start(id)
      const prompt: string = e.prompt?.text ?? ""
      const out = await hook({
        ...base(id),
        hook_event_name: "UserPromptSubmit",
        prompt_id: String(e.messageID ?? ""),
        prompt,
      })
      if (typeof out?.prompt === "string" && e.prompt && typeof e.prompt.text === "string") {
        e.prompt.text = out.prompt
      }
      setManual(id, out?.hookSpecificOutput?.additionalContext)
      notify(out?.systemMessage)
    })
  } catch {
    /* hook not available on this OpenCode release */
  }

  try {
    await ctx.session.hook("context", async (e: any) => {
      const id: string = e.sessionID
      if (!id || !Array.isArray(e.system)) return
      let text = manuals.get(id)
      if (text === undefined) {
        const out = await hook({ ...base(id), hook_event_name: "Context" })
        text = out?.hookSpecificOutput?.additionalContext ?? ""
        manuals.set(id, text)
      }
      if (!text) return
      const already = e.system.some((entry: any) => textOf(entry) === text)
      if (!already) e.system.push({ type: "text", text })
    })
  } catch {
    /* hook not available on this OpenCode release */
  }

  try {
    await ctx.tool.hook("execute.after", async (e: any) => {
      const id: string = e.sessionID
      if (!id || disabled()) return
      if (e.status !== "completed") return
      const result = e.result
      const content = textOf(result?.content) || String(result?.output ?? "")
      if (!content) return
      const meta = result?.metadata ?? e.metadata ?? {}
      const exit = typeof meta?.exit === "number" ? meta.exit : undefined
      const out = await hook({
        ...base(id),
        hook_event_name: "PostToolUse",
        tool_name: e.tool,
        tool_use_id: e.id,
        tool_input: e.input ?? {},
        tool_response: {
          content,
          isError: exit !== undefined && exit !== 0,
          exit_code: exit,
        },
      })
      if (typeof out?.updatedToolOutput === "string") {
        deliverOutput(e, true, result, out.updatedToolOutput)
      }
      notify(out?.systemMessage)
    })
  } catch {
    /* hook not available on this OpenCode release */
  }

  try {
    await ctx.tool.transform((editor: any) => {
      editor.namespace({
        name: "leancode",
        description: "LeanCode terse voice and recoverable tool-output compression",
      })
      editor.add({
        name: "retrieve",
        description:
          "Retrieve the exact original tool output that LeanCode replaced with a smaller recoverable form. Use the lc1:<hex> handle from a compression note.",
        input: {
          type: "object",
          properties: {
            handle: {
              type: "string",
              description: "LeanCode handle such as lc1:<sha256> from a compression note",
            },
          },
          required: ["handle"],
          additionalProperties: false,
        },
        options: { namespace: "leancode", codemode: true },
        execute: async (rawInput: any) => {
          const handle = typeof rawInput?.handle === "string" ? rawInput.handle.trim() : ""
          const result = runRetrieve(handle)
          return {
            content: result.content,
            metadata: { tool: "leancode", action: "retrieve", handle, ok: result.ok },
          }
        },
      })
    })
  } catch {
    /* tool registration not available on this OpenCode release */
  }

  const controller = new AbortController()
  ;(async () => {
    try {
      for await (const ev of ctx.event.subscribe({ signal: controller.signal })) {
        const type: string = ev?.type ?? ""
        const p = ev?.properties ?? ev?.data ?? ev
        const id: string = p?.sessionID ?? p?.session_id ?? p?.info?.id ?? ""
        if (!id) continue
        if (type === "session.created" && (p?.parentID || p?.info?.parentID)) {
          children.add(id)
        } else if (type === "session.deleted") {
          await end(id, "deleted")
        }
      }
    } catch {
      /* fail open on stream errors */
    }
  })()

  return () => {
    controller.abort()
    started.clear()
    children.clear()
    manuals.clear()
  }
}

export default {
  id: "leancode",
  setup,
}
