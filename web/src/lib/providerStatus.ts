import type { ProviderStatus } from "./types";

/** The single predicate used by every thread surface. */
export function isWorkingProvider(provider: ProviderStatus): boolean {
  if (provider.selectable !== undefined) return provider.selectable;
  return Boolean(
    provider.available &&
      provider.runnable !== false &&
      provider.authenticated === true,
  );
}

export function providerBlockReason(provider: ProviderStatus): string {
  switch (provider.blocked_reason) {
    case "not_installed":
      return "Not installed";
    case "not_runnable":
      return "Detected, not runnable yet";
    case "sign_in_required":
      return "Sign-in needed";
    case "auth_unknown":
      return "Sign-in not confirmed";
    default:
      if (!provider.available) return "Not installed";
      if (provider.runnable === false) return "Detected, not runnable yet";
      if (provider.authenticated === false) return "Sign-in needed";
      if (provider.authenticated !== true) return "Sign-in not confirmed";
      return "Ready";
  }
}

export function workingProviders(providers: ProviderStatus[]): ProviderStatus[] {
  return providers.filter(isWorkingProvider);
}
