import { useQuery } from "@tanstack/react-query";
import { listSshHosts, resolveSshHost, testSshConnection } from "@/lib/api/ssh-config";
import { qk } from "./keys";

export function useSshHosts() {
  return useQuery({ queryKey: qk.hosts.all, queryFn: listSshHosts });
}

export function useResolveSshHost(alias: string) {
  return useQuery({
    queryKey: qk.hosts.resolved(alias),
    queryFn: () => resolveSshHost(alias),
    enabled: alias.length > 0,
  });
}

export function useTestSshConnection(alias: string) {
  return useQuery({
    queryKey: qk.hosts.test(alias),
    queryFn: () => testSshConnection(alias),
    enabled: alias.length > 0,
  });
}
