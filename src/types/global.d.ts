declare global {
  interface Window {
    __pidroidTest?: {
      setCredential: (provider: string, key: string) => Promise<void>;
      getCredential: (provider: string) => Promise<string | null>;
      removeCredential: (provider: string) => Promise<void>;
    };
  }
}
export {};
