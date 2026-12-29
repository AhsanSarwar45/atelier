/** The name and icon a task type is drawn with. Agents write the type as `ui_change`. */
import {
  Aperture, Blocks, Bug, ClipboardCheck, FileText, FlaskConical, Gauge, Hammer, ImageOff, LayoutDashboard, ListTodo, MonitorX, Package,
  PaintbrushVertical, Search, ShieldCheck, Sparkles, Tag, Wrench, type LucideIcon,
} from 'lucide-react';

const ICONS: Record<string, LucideIcon> = {
  bug: Bug,
  feature: Sparkles,
  ui_change: PaintbrushVertical,
  ui_feature: LayoutDashboard,
  ui_bug: MonitorX,
  render_change: Aperture,
  render_feature: Blocks,
  render_bug: ImageOff,
  optimization: Gauge,
  plan: ListTodo,
  investigation: Search,
  refactor: Hammer,
  tests: FlaskConical,
  review: ClipboardCheck,
  qa: ShieldCheck,
  docs: FileText,
  chore: Wrench,
  general: Package,
};

/** Words written in capitals. */
const CAPITALS = new Set(['ui', 'qa', 'api', 'cli', 'ux']);

/** `ui_change` as "UI change". */
export function taskTypeName(type: string): string {
  return type
    .split(/[_\-\s]+/)
    .filter(Boolean)
    .map((word, at) => (CAPITALS.has(word) ? word.toUpperCase() : at === 0 ? word[0]!.toUpperCase() + word.slice(1) : word))
    .join(' ');
}

/** The type's icon; a type the user or project added gets a tag. */
export const taskTypeIcon = (type: string): LucideIcon => (Object.hasOwn(ICONS, type) ? ICONS[type]! : Tag);
