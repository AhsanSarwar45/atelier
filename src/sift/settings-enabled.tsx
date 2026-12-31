/** The settings of an enabled Sift. */
'use client';

import { createElement, useState } from 'react';

import { Plus, X, type LucideIcon } from 'lucide-react';

import { SettingRow, SettingsGroup } from '@/components/settings/section';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Panel } from '@/components/ui/panel';
import { Popover, PopoverContent, PopoverTrigger } from '@/components/ui/popover';
import { ReadFailed } from '@/components/ui/read-failed';
import { Row } from '@/components/ui/row';
import { Switch } from '@/components/ui/switch';
import { useFieldIds } from '@/hooks/use-field-ids';
import { toast } from '@/hooks/use-toast';
import { AccountRows } from '@/sift/accounts';
import { AgentChoice } from '@/sift/agent-choice';
import { api, type Agent, type Part, type SegmentAction, type Settings, type SiftStatus } from '@/sift/api';
import { why } from '@/sift/ask';
import { CustomCriteria } from '@/sift/criteria';
import { Named, NumberField, Pick, type Choice } from '@/sift/fields';
import { criterionIcon, SEGMENT_ICON } from '@/sift/icons';
import { useSettings, useStatus } from '@/sift/live';
import { ProgressRing } from '@/sift/ring';
import { downloadAgain } from '@/sift/switch';
import { count, CRITERIA, downloadName, language, moment, SEGMENT, SEGMENT_ACTION, size, usageShare } from '@/sift/words';

const PARTS: { part: Part; name: string; description: string }[] = [
  { part: 'scoring', name: 'Scoring', description: 'Needs image input and web search' },
  { part: 'sorting', name: 'Sorting', description: 'First look at new titles, and your criteria' },
  { part: 'translation', name: 'Translation', description: 'Transcripts and chapter names' },
];
const INTERVALS: Choice[] = [[5, '5 minutes'], [15, '15 minutes'], [30, '30 minutes'], [60, '1 hour'], [180, '3 hours'], [720, '12 hours']].map(([value, label]) => ({ value: String(value), label: String(label) }));
const ACTIONS: Choice[] = Object.entries(SEGMENT_ACTION).map(([value, label]) => ({ value, label }));

/** One tab of the page: `general`, `accounts`, `ai` or `points`. */
export function EnabledSettings({ tab, oldApp }: { tab: string; oldApp: boolean }) {
  const { data: settings, error, refetch } = useSettings();
  const { data: status } = useStatus();
  const save = (changes: object) =>
    void api.change(changes).then(refetch, (refused) => {
      toast({ title: 'Couldn’t save the setting.', description: why(refused), variant: 'destructive' });
      refetch();
    });

  if (tab === 'accounts') {
    return (
      <SettingsGroup>
        <AccountRows />
      </SettingsGroup>
    );
  }
  const unread = !settings && error && <ReadFailed what="Couldn’t load Sift’s settings." why={error.message} onRetry={refetch} />;
  if (tab === 'ai') return settings ? <AiFields settings={settings} save={save} /> : unread;
  if (tab === 'points') return settings ? <PointFields settings={settings} save={save} refetch={refetch} /> : unread;
  return (
    <>
      {status && <Install install={status.install} />}
      {settings ? <GeneralFields settings={settings} save={save} /> : unread}
      {oldApp && <Import />}
      <p className="text-xs text-t-muted">
        Skip segments come from{' '}
        <a href="https://sponsor.ajay.app" target="_blank" rel="noreferrer" className="underline underline-offset-2 hover:text-t-primary">
          SponsorBlock
        </a>
        , licensed under{' '}
        <a href="https://creativecommons.org/licenses/by-nc-sa/4.0/" target="_blank" rel="noreferrer" className="underline underline-offset-2 hover:text-t-primary">
          CC BY-NC-SA 4.0
        </a>
        .{status?.ytDlp && ` yt-dlp ${status.ytDlp}.`}
      </p>
    </>
  );
}

/** What is still being downloaded, or is missing. */
function Install({ install }: { install: SiftStatus['install'] }) {
  const [asking, setAsking] = useState(false);
  if (install.state === 'downloading') {
    const what = `Downloading ${downloadName(install.item)}`;
    return (
      <Panel className="mb-8 flex items-center gap-3 text-sm">
        <ProgressRing value={install.percent} label={what} />
        <div className="min-w-0">
          <p className="text-t-secondary">{what}</p>
          {install.total && <p className="tabular-nums text-t-tertiary">{`${size(install.bytes ?? 0)} of ${size(install.total)}`}</p>}
        </div>
      </Panel>
    );
  }
  if (install.state === 'failed') {
    const again = async () => {
      setAsking(true);
      await downloadAgain().catch((refused) => toast({ title: 'Couldn’t start the download.', description: why(refused), variant: 'destructive' }));
      setAsking(false);
    };
    return <ReadFailed className="mb-8" what={`Couldn’t download ${downloadName(install.item)}.`} why={install.reason} onRetry={asking ? undefined : () => void again()} />;
  }
  if (install.state === 'needs') {
    return (
      <Panel tone="attention" className="mb-8">
        <ul className="space-y-1 text-sm">
          {(install.missing ?? []).map((one) => (
            <li key={one.name}>
              <span className="font-medium text-t-primary">{one.name} is not installed.</span> <span className="text-t-secondary">{one.without}</span>
            </li>
          ))}
        </ul>
      </Panel>
    );
  }
  return null;
}

interface FieldsProps {
  settings: Settings;
  save: (changes: object) => void;
}

function GeneralFields({ settings, save }: FieldsProps) {
  const fieldId = useFieldIds();
  const { notifications } = settings;
  return (
    <>
      <SettingsGroup title="Videos">
        <SettingRow label="Search interval">
          <Pick label="Search interval" value={String(settings.searchMinutes)} choices={settings.searchMinutes ? INTERVALS : [{ value: '0', label: 'Never' }, ...INTERVALS]} onChange={(minutes) => save({ searchMinutes: Number(minutes) })} />
        </SettingRow>
      </SettingsGroup>

      <SettingsGroup title="Languages">
        <SettingRow stack label="Languages you understand" description="Videos in these languages are not translated">
          <Languages settings={settings} onChange={(languages) => save({ languages })} />
        </SettingRow>
        <SettingRow label="Translate in the background" description="When disabled, a video is translated when you open it" htmlFor={fieldId('translate')}>
          <Switch id={fieldId('translate')} checked={settings.backgroundTranslation} onCheckedChange={(backgroundTranslation) => save({ backgroundTranslation })} />
        </SettingRow>
      </SettingsGroup>

      <SettingsGroup title="Skip segments" description="YouTube videos only.">
        {Object.entries(SEGMENT).map(([category, label]) => (
          <SettingRow key={category} icon={iconOf(SEGMENT_ICON[category])} label={label}>
            <Pick label={label} value={settings.segments[category] ?? 'off'} choices={ACTIONS} onChange={(action) => save({ segments: { [category]: action as SegmentAction } })} />
          </SettingRow>
        ))}
      </SettingsGroup>

      <SettingsGroup title="Notifications">
        <SettingRow label="Notify about high scores" htmlFor={fieldId('notify')}>
          <Switch id={fieldId('notify')} checked={notifications.enabled} onCheckedChange={(enabled) => save({ notifications: { enabled } })} />
        </SettingRow>
        <SettingRow label="Notify from score">
          <NumberField label="Notify from score" min={0} max={100} value={notifications.from} onChange={(from) => save({ notifications: { from } })} />
        </SettingRow>
        <SettingRow label="Maximum per day">
          <NumberField label="Maximum per day" min={0} max={50} whole value={notifications.perDay} onChange={(perDay) => save({ notifications: { perDay } })} />
        </SettingRow>
      </SettingsGroup>
    </>
  );
}

function AiFields({ settings, save }: FieldsProps) {
  const fieldId = useFieldIds();
  const { ai, usage } = settings;
  const share = usageShare(usage);
  const shareText = share ? `Sift used ${share} with ${count(usage.videos ?? 0, 'video')}` : usage.known === false ? 'This account reports no weekly usage, so only the daily limit applies' : 'Pauses scoring until the account’s limit resets';
  return (
    <>
      <SettingsGroup title="Agents" description="Changes apply to new videos.">
        {PARTS.map(({ part, name, description }) => (
          <SettingRow key={part} stack label={name} description={part === 'scoring' && !ai.scoring.model ? 'Nothing is scored until you select a model' : description}>
            <AgentChoice name={name} agent={shown(ai[part])} offered={ai[part].offered} onChange={(agent) => save({ ai: { [part]: part === 'scoring' ? agent : own(agent, ai.scoring) } })} />
          </SettingRow>
        ))}
      </SettingsGroup>

      <SettingsGroup title="Limits">
        <SettingRow label="Pause scoring" htmlFor={fieldId('paused')}>
          <Switch id={fieldId('paused')} checked={settings.paused} onCheckedChange={(paused) => save({ paused })} />
        </SettingRow>
        <SettingRow label="Daily limit">
          <NumberField label="Daily limit" unit="videos" min={0} max={1000} whole value={settings.dailyLimit} onChange={(dailyLimit) => save({ dailyLimit })} />
        </SettingRow>
        <SettingRow label="Weekly usage limit" description={usage.until ? `${shareText}. Paused until ${moment(usage.until)}` : shareText}>
          <NumberField label="Weekly usage limit" unit="%" min={0} max={100} value={usage.limitPercent} onChange={(limitPercent) => save({ usage: { limitPercent } })} />
        </SettingRow>
      </SettingsGroup>
    </>
  );
}

function PointFields({ settings, save, refetch }: FieldsProps & { refetch: () => void }) {
  const { criteria, defaults } = settings;
  const usual = Object.entries(defaults).every(([name, range]) => criteria[name]?.low === range.low && criteria[name]?.high === range.high);
  return (
    <>
      <SettingsGroup
        title="Points"
        description="Every score starts at 50."
        actions={
          <Button variant="outline" size="sm" disabled={usual} onClick={() => save({ criteria: defaults })}>
            Reset points
          </Button>
        }
      >
        {Object.entries(CRITERIA).flatMap(([name, label]) => {
          const range = criteria[name] ?? defaults[name];
          if (!range) return [];
          const oneWay = defaults[name]?.low === 0;
          const field = (which: 'low' | 'high', text: string) => (
            <NumberField label={text} caption={text} min={-100} max={100} value={range[which]} onChange={(points) => save({ criteria: { [name]: { [which]: points } } })} />
          );
          return [
            <Named key={name} icon={iconOf(criterionIcon(name))} name={label}>
              <div className="flex items-center gap-4">
                {!oneWay && field('low', 'Lowest')}
                {field('high', oneWay ? 'Points' : 'Highest')}
              </div>
            </Named>,
          ];
        })}
      </SettingsGroup>

      <CustomCriteria custom={settings.custom} refetch={refetch} />
    </>
  );
}

const iconOf = (icon: LucideIcon | undefined) => icon && createElement(icon);

/** The agent in use: what was not chosen comes from Scoring. */
const shown = (part: Settings['ai'][Part]): Agent => ({
  provider: part.provider ?? part.used?.provider ?? null,
  profile: part.provider ? part.profile : (part.used?.profile ?? null),
  model: part.model ?? part.used?.model ?? null,
  effort: part.effort,
});

/** Leaves the account out where it is Scoring's, so that it follows a change there. */
const own = (agent: Agent, scoring: Agent): Agent => (agent.provider === scoring.provider && agent.profile === scoring.profile ? { ...agent, provider: null, profile: null } : agent);

function Languages({ settings, onChange }: { settings: Settings; onChange: (languages: string[]) => void }) {
  const chosen = settings.languages;
  const named = settings.knownLanguages.map((code) => ({ code, name: language(code) })).sort((a, b) => a.name.localeCompare(b.name));
  return (
    <div className="flex flex-wrap items-center gap-2">
      {chosen.map((code) => (
        <Badge key={code} variant="secondary" size="lg">
          {language(code)}
          {/* Everything is translated into English, so it stays. */}
          {code !== 'en' && (
            <Button mode="icon" size="inherit" variant="dim" aria-label={`Remove ${language(code)}`} onClick={() => onChange(chosen.filter((one) => one !== code))}>
              <X className="size-3.5" aria-hidden="true" />
            </Button>
          )}
        </Badge>
      ))}
      <Popover>
        <PopoverTrigger asChild>
          <Button variant="outline" size="sm">
            <Plus aria-hidden="true" /> Add language
          </Button>
        </PopoverTrigger>
        <PopoverContent align="end" className="max-h-72 w-56 overflow-y-auto p-1">
          <div role="listbox" aria-label="Languages" aria-multiselectable="true">
            {named.filter((one) => one.code !== 'en').map((one) => {
              const selected = chosen.includes(one.code);
              return (
                <Row
                  key={one.code}
                  role="option"
                  aria-selected={selected}
                  selected={selected}
                  inset="sm"
                  radius="md"
                  onClick={() => onChange(selected ? chosen.filter((code) => code !== one.code) : [...chosen, one.code])}
                >
                  {one.name}
                </Row>
              );
            })}
          </div>
        </PopoverContent>
      </Popover>
    </div>
  );
}

function Import() {
  const [state, setState] = useState<'idle' | 'busy' | { done: string } | { failed: string }>('idle');
  const run = async () => {
    setState('busy');
    try {
      const moved = await api.importOld();
      setState({ done: `Imported ${count(moved.youtube, 'YouTube video')}, ${count(moved.bilibili, 'Bilibili video')} and ${count(moved.topics, 'topic')}` });
    } catch (refused) {
      setState({ failed: why(refused) });
    }
  };
  if (typeof state === 'object' && 'failed' in state) return <ReadFailed className="mb-8" what="Couldn’t import from the old Sift app." why={state.failed} onRetry={() => void run()} />;
  return (
    <SettingsGroup title="Old Sift app">
      <SettingRow label="Videos, scores, topics and settings" description={typeof state === 'object' ? <span role="status">{state.done}</span> : undefined}>
        <Button variant="outline" size="sm" loading={state === 'busy'} onClick={() => void run()}>
          Import from the old Sift app
        </Button>
      </SettingRow>
    </SettingsGroup>
  );
}
