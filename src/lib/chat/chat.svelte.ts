// The Stashling chat conversation (ported from Kayoiji's textpad). Handles starting and stopping
// the AI process, sending, and replying to permission requests and questions.
// The screen (ChatView.svelte) only shows this state and calls the operations.
import { createProtocol } from './agents';
import type {
  ChatHost,
  ChatProtocol,
  Item,
  PermissionDecision,
  PermissionItem,
  QuestionItem
} from '$ai-chat/types.ts';
import { chatPrompt, describeContext, INSTRUCTIONS, type ChatContext } from './context';
import { createFmProtocol, type FmProtocol } from '$ai-chat/fm.ts';

export type Provider = 'claude' | 'codex' | 'fm';

export const PROVIDERS: { value: Provider; label: string }[] = [
  { value: 'claude', label: 'Claude Code' },
  { value: 'codex', label: 'Codex' },
  { value: 'fm', label: 'fm (Apple)' }
];

export function isProvider(value: unknown): value is Provider {
  return PROVIDERS.some((provider) => provider.value === value);
}

/** AIs whose model can be chosen. fm has only one model. */
export type ModelProvider = Exclude<Provider, 'fm'>;

/** The model selected at first. Empty means each CLI's default model. */
export const DEFAULT_MODELS: Record<ModelProvider, string> = {
  claude: 'claude-sonnet-5-5',
  codex: 'gpt-6.2-sol'
};

/** Suggestions shown in the model input. Names not listed here can be typed too. */
export const MODEL_SUGGESTIONS: Record<ModelProvider, string[]> = {
  claude: ['claude-sonnet-5-5', 'claude-haiku-5-5', 'claude-opus-5-5', 'claude-fable-5-2'],
  codex: ['gpt-6.2-sol']
};

/** The gateway to the Rust `agent` commands. Replaced in tests. */
export interface AgentIo {
  reset(): Promise<{ highestId: number; generation: number; cwd: string }>;
  start(
    id: number,
    generation: number,
    agent: ModelProvider,
    instructions: string,
    model: string,
    inherit: boolean
  ): Promise<void>;
  respond(id: number, generation: number, conversation: number, prompt: string, instructions: string): Promise<void>;
  write(id: number, line: string): Promise<void>;
  stop(id: number, generation: number): Promise<void>;
}

// Codex runs in a read-only sandbox. The approval policy is never, so it does not ask to run
// outside the sandbox. If it could ask, a command approved on screen would run outside the sandbox.
const CODEX_THREAD = { sandbox: 'read-only', approvalPolicy: 'never', developerInstructions: INSTRUCTIONS };

export class Chat {
  provider = $state<Provider>('claude');
  /** The model per AI. Empty means the CLI's default. */
  models = $state<Record<ModelProvider, string>>({ ...DEFAULT_MODELS });
  /**
   * Whether Claude Code and Codex load the user's usual settings (MCP servers, hooks, permission
   * rules, skills). Off by default. When loaded, they run outside the sandbox.
   */
  inherit = $state(false);
  items = $state<Item[]>([]);
  /** Can accept a message. */
  ready = $state(false);
  /** In the middle of answering. */
  busy = $state(false);
  starting = $state(false);
  /** Usage limit display (e.g. "5h 25% · 7d 43%"). */
  usage = $state('');
  /** The folder the AI was started in. */
  cwd = $state('');
  /**
   * Advances when an item is added and when an existing item is updated by streaming. Auto-scroll to the end of the conversation
   * watches it.
   */
  revision = $state(0);

  private readonly io: AgentIo;
  private generation = 0;
  private nextId = 0;
  private opened = false;
  private initializing: Promise<void> | null = null;
  /** Number of sends. Ties a stop to the turn that was running when it was pressed. */
  private turns = 0;
  /**
   * The current conversation's number. The process ID for Claude Code and Codex, the conversation
   * log number for fm.
   */
  private conversation: number | null = null;
  /** The ID of the fm process that is answering. */
  private turn: number | null = null;
  /** The conversation was stopped. Output arriving after the stop is discarded. */
  private stopped = false;
  private protocol: ChatProtocol | null = null;
  private fm: FmProtocol | null = null;
  private sessionId: string | null = null;
  /**
   * Context the AI has received in this conversation. Remembered so the same content is not sent
   * again.
   */
  private sent: ChatContext | null = null;
  /** Context being sent. Moved to `sent` once the AI receives it. */
  private sending: ChatContext | null = null;

  constructor(io: AgentIo) {
    this.io = io;
  }

  /**
   * Called when the screen loads. If an AI started by a previous screen is still running, the Rust
   * side ends it. The number and generation are received from Rust here. Starting the AI before
   * receiving them is refused by Rust.
   */
  init(): Promise<void> {
    this.initializing ??= this.io
      .reset()
      .then((reset) => {
        this.nextId = reset.highestId;
        this.generation = reset.generation;
        this.cwd = reset.cwd;
      })
      .catch((cause) => {
        this.initializing = null;
        throw cause;
      });
    return this.initializing;
  }

  /** Called when the chat is opened. Starts the AI the first time it is opened. */
  async open(): Promise<void> {
    if (this.opened) return;
    this.opened = true;
    // Stay "starting" while waiting for initialization too, and refuse restarts and AI switches.
    this.starting = true;
    try {
      await this.init();
    } catch (cause) {
      this.opened = false;
      this.starting = false;
      this.note(String(cause), true);
      return;
    }
    await this.launch(null);
  }

  /** Changes whether the usual settings are loaded. The conversation restarts with that setting. */
  async setInherit(inherit: boolean): Promise<void> {
    if (inherit === this.inherit || this.starting) return;
    this.inherit = inherit;
    if (this.opened && this.provider !== 'fm') await this.restart();
  }

  /** Changes the current AI's model. The conversation restarts with that model. */
  async setModel(model: string): Promise<void> {
    const provider = this.provider;
    if (provider === 'fm' || this.starting) return;
    const next = model.trim();
    if (next === this.models[provider]) return;
    this.models[provider] = next;
    if (this.opened) await this.restart();
  }

  async setProvider(provider: Provider): Promise<void> {
    // Do not switch while starting (restarts are refused then, so the display and the state would
    // disagree).
    if (provider === this.provider || this.starting) return;
    this.provider = provider;
    if (this.opened) await this.restart();
  }

  /**
   * Discards the conversation and starts over. With `resume`, only the process is restarted,
   * continuing that conversation.
   */
  async restart(resume: string | null = null): Promise<void> {
    if (this.starting) return;
    this.starting = true;
    try {
      // If initialization failed, do not start (we would keep waiting for a response without ever
      // receiving the AI's output).
      await this.init();
    } catch (cause) {
      this.starting = false;
      this.note(String(cause), true);
      return;
    }
    this.stopped = true;
    this.ready = false;
    this.busy = false;
    const running = [this.conversation, this.turn].filter((id): id is number => id !== null);
    this.conversation = null;
    this.turn = null;
    try {
      // fm's conversation number is not a process ID, but stopping a nonexistent ID does nothing.
      for (const id of running) await this.io.stop(id, this.generation);
    } catch (cause) {
      this.starting = false;
      this.note(String(cause), true);
      return;
    }
    if (!resume) {
      this.items = [];
      this.usage = '';
      this.sessionId = null;
      this.sent = null;
    }
    // When restarting while keeping the conversation, invalidate the permission requests and
    // questions awaiting a reply. The new process numbers its requests from the start again, so
    // pressing a kept card would answer a different request with the same number.
    for (const item of this.items) {
      if (item.kind === 'permission' && !item.decision) item.decision = 'deny';
      if (item.kind === 'question' && !item.decision) item.decision = 'declined';
    }
    this.sending = null;
    await this.launch(resume);
  }

  /** Sends one message. True if accepted. The answer arrives in `items`. */
  send(request: string, context: ChatContext): boolean {
    if (!this.ready || this.busy || !this.protocol) return false;
    this.items.push({ kind: 'user', text: request });
    this.note(describeContext(context, this.sent));
    this.busy = true;
    this.turns++;
    this.sending = context;
    void this.protocol.send(chatPrompt(request, context, this.sent));
    return true;
  }

  async interrupt(): Promise<void> {
    const protocol = this.protocol;
    const turn = this.turns;
    // If the turn ended and the next turn started while waiting, do not stop the next turn.
    const live = () => !this.stopped && this.protocol === protocol && this.turns === turn && this.busy;
    if (!protocol || !live()) return;
    // Decline any permission requests or questions awaiting a reply before stopping.
    for (const item of this.items) {
      if (!live()) return;
      if (item.kind === 'permission' && !item.decision) await this.respondPermission(item, 'deny');
      if (item.kind === 'question' && !item.decision) await this.answerQuestion(item, null);
    }
    if (!live()) return;
    const interrupted = await protocol.interrupt();
    if (live() && !interrupted) this.note('Could not stop. Use "New chat" to end the AI.', true);
  }

  async respondPermission(item: PermissionItem, decision: PermissionDecision): Promise<void> {
    if (this.stopped || !this.protocol || !this.items.includes(item) || item.decision) return;
    const protocol = this.protocol;
    // Decide before sending. Pressing twice does not send twice. If sending fails, the engine puts
    // it back to undecided.
    item.decision = decision;
    await protocol.respondPermission(item, decision);
    // If the process was restarted while sending, the engine treats it as "could not send" and puts
    // it back to undecided. The card belongs to the previous process, so do not leave it pressable
    // (it would answer a different request with the same number in the new process).
    if (this.protocol !== protocol && !item.decision) item.decision = 'deny';
  }

  /** Answers a question. `answers` maps question text → answer. null declines without answering. */
  async answerQuestion(item: QuestionItem, answers: Record<string, string> | null): Promise<void> {
    if (this.stopped || !this.protocol?.answerQuestion || !this.items.includes(item) || item.decision) return;
    const protocol = this.protocol;
    item.decision = answers ? 'answered' : 'declined';
    item.answers = answers ?? {};
    await protocol.answerQuestion?.(item, answers);
    if (this.protocol !== protocol && !item.decision) item.decision = 'declined';
  }

  /**
   * Whether to show the thinking indicator. So that items that ended without being closed (when the
   * process exits) do not keep animating, only items after the user's last message, while
   * answering, show it.
   */
  thinking(item: Item): boolean {
    if (item.kind !== 'thinking' || !item.streaming || !this.busy) return false;
    for (let index = this.items.length - 1; index >= 0; index--) {
      if (this.items[index] === item) return true;
      if (this.items[index].kind === 'user') return false;
    }
    return false;
  }

  /** One line that Claude Code or Codex wrote to stdout. */
  line(id: number, line: string): void {
    if (id !== this.conversation || this.stopped) return;
    try {
      this.protocol?.handleMessage(JSON.parse(line));
    } catch (cause) {
      this.note(`Could not read the AI output: ${cause}`, true);
    }
    this.revision++;
  }

  /** A continuation of the answer that fm wrote to stdout. */
  chunk(id: number, text: string): void {
    if (id === this.turn) this.fm?.handleChunk(text);
  }

  stderr(id: number, line: string): void {
    if (id === this.turn || (id === this.conversation && !this.stopped)) this.note(line, true);
  }

  exit(id: number, code: number | null): void {
    if (id === this.turn) {
      this.turn = null;
      this.fm?.handleExit(code);
      return;
    }
    if (id !== this.conversation || this.stopped) return;
    this.ready = false;
    this.busy = false;
    this.stopped = true;
    this.note(`The AI exited (code ${code ?? 'unknown'}). Use "New chat" to reconnect.`, true);
  }

  private note(text: string, error = false): void {
    this.items.push({ kind: 'note', text, level: error ? 'error' : 'info' });
    this.revision++;
  }

  private async launch(resume: string | null): Promise<void> {
    this.starting = true;
    this.ready = false;
    this.stopped = false;
    const id = ++this.nextId;
    this.conversation = id;
    const provider = this.provider;
    // Restarting the process changes the number. Do not let calls arriving late from the previous
    // process rewrite the current state.
    const live = () => this.conversation === id && !this.stopped;
    const chat = this;
    // Writes are handed to Rust one at a time, in the order requested. Handing them over together
    // can reorder their arrival (e.g. the next message arriving before the stop instruction).
    let writing: Promise<unknown> = Promise.resolve();
    const write = async (payload: unknown): Promise<boolean> => {
      if (!live()) return false;
      try {
        await this.io.write(id, JSON.stringify(payload));
        return live();
      } catch (cause) {
        if (live()) {
          this.ready = false;
          this.busy = false;
          this.note(String(cause), true);
        }
        return false;
      }
    };
    const host: ChatHost = {
      // The engine looks up items here to rewrite them even after waiting. Do not show the current
      // conversation's items to the previous conversation's gateway.
      get items() {
        return live() ? chat.items : [];
      },
      push: (item) => {
        if (!live()) return;
        this.items.push(item);
        this.revision++;
      },
      note: (text, level) => {
        if (live()) this.note(text, level === 'error');
      },
      scrollToBottom: () => {
        this.revision++;
      },
      write: (payload) => {
        const written = writing.then(() => write(payload));
        writing = written;
        return written;
      },
      setBusy: (busy) => {
        if (!live()) return;
        this.busy = busy;
        this.revision++;
      },
      turnStarted: () => {
        if (!live() || !this.sending) return;
        this.sent = this.sending;
        this.sending = null;
      },
      setReady: (ready) => {
        if (live()) this.ready = ready;
      },
      setSession: (session) => {
        if (!live()) return;
        this.sessionId = session?.sessionId || null;
        if (session) this.note([session.model, session.detail].filter(Boolean).join(' · '));
      },
      setUsage: (usage) => {
        if (live()) this.usage = usage ?? '';
      },
      setWorkingDirectory: (cwd) => {
        if (live()) this.cwd = cwd;
      },
      setCommands: () => {},
      setModels: () => {},
      clear: () => {
        if (!live()) return;
        this.items = [];
        this.sent = null;
      },
      restart: (message) => {
        if (!live()) return;
        this.note(message);
        void this.restart(this.sessionId);
      },
      interruptFailed: (message) => {
        if (live()) this.note(message, true);
      }
    };

    if (provider === 'fm') {
      this.fm = createFmProtocol(host, {
        respond: async (prompt) => {
          const turn = ++this.nextId;
          this.turn = turn;
          try {
            await this.io.respond(turn, this.generation, id, prompt, INSTRUCTIONS);
            return live();
          } catch (cause) {
            // If stopped while waiting for the start, Rust refuses to start. Do not show that as an
            // error.
            if (live() && this.turn === turn) {
              this.turn = null;
              this.note(
                `${cause}. fm is Apple's command that ships with macOS 27 and later; choose another AI if it is missing.`,
                true
              );
            }
            return false;
          }
        },
        stop: async () => {
          const turn = this.turn;
          this.turn = null;
          if (turn !== null) await this.io.stop(turn, this.generation);
        }
      });
      this.protocol = this.fm;
      this.fm.start();
      this.starting = false;
      return;
    }

    this.fm = null;
    const model = this.models[provider];
    this.protocol = createProtocol(provider, host, {
      resume,
      // When restarted, the conversation is still on screen.
      replayHistory: false,
      threadParams: { ...CODEX_THREAD, ...(model ? { model } : {}) },
      // When not running with the usual settings, the MCP servers are stopped at startup. Do not
      // start a conversation if stopping them failed.
      requireNoMcpTools: !this.inherit,
      readClaudeSessions: async () => ''
    });
    try {
      await this.io.start(id, this.generation, provider, INSTRUCTIONS, model, this.inherit);
      if (!live()) {
        await this.io.stop(id, this.generation);
        return;
      }
      this.protocol.start();
    } catch (cause) {
      const name = PROVIDERS.find((entry) => entry.value === provider)?.label ?? provider;
      if (live()) this.note(`${cause}. Install ${name} and sign in, then press "New chat".`, true);
    } finally {
      if (this.conversation === id) this.starting = false;
    }
  }
}
