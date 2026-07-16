import { reconstructFromHistory } from "../reconstruct";

interface FormDetails {
  formId: string;
  fields?: Record<string, unknown>;
}

export function reconstructForm(history: unknown[], formId: string): Record<string, unknown> | undefined {
  const map = reconstructFromHistory<FormDetails>(
    history,
    "form",
    (d) => d.formId,
  );
  return map.get(formId)?.fields;
}
