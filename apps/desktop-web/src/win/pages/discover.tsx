import { EmptyState } from "../ui";
export function DiscoverList() { return <div style={{ padding: 16 }}>发现列表（G4 实现）</div>; }
export function DiscoverContent(_: { sub?: string }) { return <EmptyState icon="compass" text="发现（G4 实现）" />; }
