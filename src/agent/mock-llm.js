import { createAssistantMessageEventStream } from "@earendil-works/pi-ai";
const MOCK_API = "mock";
const MOCK_PROVIDER = "mock";
const MOCK_MODEL_ID = "mock-model";
const ZERO_USAGE = {
    input: 0,
    output: 0,
    cacheRead: 0,
    cacheWrite: 0,
    totalTokens: 0,
    cost: { input: 0, output: 0, cacheRead: 0, cacheWrite: 0, total: 0 },
};
function makePartialMessage(content, stopReason = "stop") {
    return {
        role: "assistant",
        content,
        api: MOCK_API,
        provider: MOCK_PROVIDER,
        model: MOCK_MODEL_ID,
        usage: ZERO_USAGE,
        stopReason,
        timestamp: Date.now(),
    };
}
export function createMockStreamFn() {
    return function mockStreamFn(_model, context, _options) {
        const eventStream = createAssistantMessageEventStream();
        queueMicrotask(async () => {
            const userText = extractLastUserText(context) ?? "(no input)";
            const responseText = `Hello! You said: ${userText}`;
            const tokens = responseText
                .split(/(\s+)/)
                .filter((t) => t.length > 0);
            // Emit start event with an empty content array
            let partial = makePartialMessage([]);
            eventStream.push({ type: "start", partial: { ...partial } });
            // Emit text_start — add the text content block with empty text
            partial = makePartialMessage([{ type: "text", text: "" }]);
            eventStream.push({
                type: "text_start",
                contentIndex: 0,
                partial: { ...partial },
            });
            // Emit text_delta events, accumulating the text in partial
            let accumulated = "";
            for (const token of tokens) {
                accumulated += token;
                partial = makePartialMessage([{ type: "text", text: accumulated }]);
                eventStream.push({
                    type: "text_delta",
                    contentIndex: 0,
                    delta: token,
                    partial: { ...partial },
                });
                await sleep(5);
            }
            // Emit text_end with the full accumulated content
            partial = makePartialMessage([{ type: "text", text: accumulated }]);
            eventStream.push({
                type: "text_end",
                contentIndex: 0,
                content: accumulated,
                partial: { ...partial },
            });
            // Emit done with the final message
            const finalMessage = makePartialMessage([{ type: "text", text: accumulated }], "stop");
            eventStream.push({
                type: "done",
                reason: "stop",
                message: finalMessage,
            });
            eventStream.end(finalMessage);
        });
        return eventStream;
    };
}
function extractLastUserText(context) {
    const messages = context.messages ?? [];
    for (let i = messages.length - 1; i >= 0; i--) {
        const m = messages[i];
        if (m.role !== "user")
            continue;
        if (typeof m.content === "string")
            return m.content;
        if (Array.isArray(m.content)) {
            const textPart = m.content.find((c) => c?.type === "text" && typeof c.text === "string");
            if (textPart)
                return textPart.text;
        }
    }
    return undefined;
}
function sleep(ms) {
    return new Promise((resolve) => setTimeout(resolve, ms));
}
