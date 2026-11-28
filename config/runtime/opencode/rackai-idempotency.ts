export const RackAIIdempotency = async () => ({
  "chat.headers": async (
    input: { model: { providerID: string } },
    output: { headers: Record<string, string> },
  ) => {
    if (input.model.providerID === "rackai-deep-brain") {
      output.headers["Idempotency-Key"] = crypto.randomUUID();
    }
  },
});
