import { Agent } from "@earendil-works/pi-agent-core";
let nextMessageId = 1;
function allocMessageId() {
    return `msg-${nextMessageId++}`;
}
function translateAssistantMessageEvent(evt) {
    switch (evt.type) {
        case "text_start":
            return { type: "text_start", contentIndex: evt.contentIndex };
        case "text_delta":
            return {
                type: "text_delta",
                contentIndex: evt.contentIndex,
                delta: evt.delta,
            };
        case "text_end":
            return {
                type: "text_end",
                contentIndex: evt.contentIndex,
                content: evt.content,
            };
        case "done":
            return { type: "done", reason: evt.reason };
        case "error":
            return {
                type: "error",
                reason: evt.reason,
                message: evt.error.errorMessage ?? evt.reason,
            };
        default:
            // Ignore: start, thinking_*, toolcall_*
            return null;
    }
}
function sendEvent(port, event) {
    port.postMessage(event);
}
function sendResponse(port, response) {
    port.postMessage(response);
}
async function handleCommand(command, agent, port) {
    if (command.type === "prompt") {
        // Send ack immediately before starting the async agent run
        sendResponse(port, { type: "response", id: command.id, success: true });
        await agent.prompt(command.message);
    }
    else if (command.type === "abort") {
        agent.abort();
        sendResponse(port, { type: "response", id: command.id, success: true });
    }
}
export function createPiRpcServer(options) {
    const { port, streamFn, systemPrompt = "You are a helpful assistant." } = options;
    const agent = new Agent({
        streamFn: streamFn,
        initialState: {
            systemPrompt,
            messages: [],
            tools: [],
            thinkingLevel: "off",
        },
    });
    // Track the current assistant message ID so message_update/message_end
    // can reference the same ID as message_start.
    let currentAssistantMsgId;
    const unsubscribe = agent.subscribe((event) => {
        switch (event.type) {
            case "agent_start":
                sendEvent(port, { type: "agent_start" });
                break;
            case "agent_end": {
                const messageCount = Array.isArray(event.messages)
                    ? event.messages.length
                    : 0;
                sendEvent(port, { type: "agent_end", messageCount });
                break;
            }
            case "message_start": {
                const msg = event.message;
                // Only translate assistant messages; user messages are not streamed
                // to the UI via this protocol in Phase 1.
                if (msg?.role === "assistant") {
                    currentAssistantMsgId = allocMessageId();
                    sendEvent(port, {
                        type: "message_start",
                        messageId: currentAssistantMsgId,
                        role: "assistant",
                    });
                }
                break;
            }
            case "message_update": {
                if (currentAssistantMsgId !== undefined) {
                    const delta = translateAssistantMessageEvent(event.assistantMessageEvent);
                    if (delta !== null) {
                        sendEvent(port, {
                            type: "message_update",
                            messageId: currentAssistantMsgId,
                            delta,
                        });
                    }
                }
                break;
            }
            case "message_end": {
                if (currentAssistantMsgId !== undefined) {
                    sendEvent(port, {
                        type: "message_end",
                        messageId: currentAssistantMsgId,
                    });
                    currentAssistantMsgId = undefined;
                }
                break;
            }
            // turn_start, turn_end, tool_execution_* — not translated in Phase 1
            default:
                break;
        }
    });
    port.onmessage = ({ data }) => {
        const command = data;
        handleCommand(command, agent, port).catch((err) => {
            sendResponse(port, {
                type: "response",
                id: command.id,
                success: false,
                error: String(err),
            });
        });
    };
    return {
        dispose: () => {
            unsubscribe();
            agent.abort();
            port.onmessage = null;
        },
    };
}
