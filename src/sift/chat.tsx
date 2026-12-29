/** The chats about a video, beside it. Each is an ordinary chat of Atelier, and its first message creates it. */
'use client';

import { useEffect, useMemo, useRef, useState } from 'react';

import dynamic from 'next/dynamic';
import Link from 'next/link';

import { ExternalLink, MessageSquarePlus, MessageSquareText } from 'lucide-react';

import { Button } from '@/components/ui/button';
import { EmptyState } from '@/components/ui/empty-state';
import { ReadFailed } from '@/components/ui/read-failed';
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from '@/components/ui/select';
import { Tooltip } from '@/components/ui/tooltip';
import { useSteadyCallback } from '@/hooks/use-steady-callback';
import { api, type Video, type VideoChat } from '@/sift/api';
import { Loading } from '@/sift/guard';
import { useStatus } from '@/sift/live';
import type { Player } from '@/sift/player/player';
import type { ChatHost, ChatMessage } from '@/workbench/chat-host';
import type { FreshChatSettings } from '@/workbench/fresh-chat-settings';
import { useChatNames } from '@/workbench/live';
import { newId } from '@/workbench/protocol';
import type { ProviderInfo } from '@/workbench/providers';
import { useSynced } from '@/workbench/synced';
import { prefillChat } from '@/workbench/tasks/composer-prefill';
import { focusComposer } from '@/workbench/tasks/new-task';

const loadChat = () => import('@/workbench/chat-tab');
const ChatTab = dynamic(loadChat, { ssr: false, loading: Loading });
/** Has the chat ready before its panel is opened. */
export const prepareChat = () => void loadChat().catch(() => {});

/** A video's chat starts with full access, as the server starts it (server/src/sift/chats.rs). */
const fullAccess = (provider: ProviderInfo) => provider.modes.find((mode) => mode.asks === 'never')?.id;

const SUGGESTIONS = ['Summarize this video.', 'Explain what is said now.', 'Which claims are weak?'];

/** The chat last shown for each video, while the app is open. */
const shown = new Map<string, string>();

const NEW = 'sift:new-chat:';
/** The ID a video's next chat will have. It outlives a reload, as what was typed for it does. */
function nextChat(video: string): string {
  try {
    const kept = sessionStorage.getItem(NEW + video) ?? newId();
    sessionStorage.setItem(NEW + video, kept);
    return kept;
  } catch {
    return newId();
  }
}
function forgetNext(video: string): void {
  try {
    sessionStorage.removeItem(NEW + video);
  } catch {
    // Without storage nothing was kept.
  }
}

function Chats({ player, video, chats, project, refetch, takeFocus }: {
  player: Player;
  video: Video;
  chats: VideoChat[];
  project: { id: string; path: string };
  refetch: () => unknown;
  takeFocus: () => boolean;
}) {
  const [id, setId] = useState(() => {
    const last = shown.get(video.id);
    const first = chats.find((chat) => chat.id === last)?.id ?? (last ? undefined : chats[0]?.id) ?? nextChat(video.id);
    if (takeFocus()) focusComposer(first);
    return first;
  });
  /** Chats made here, which the list may not have yet. */
  const [made, setMade] = useState<readonly string[]>([]);
  const creating = useRef<{ id: string; done: Promise<unknown> } | null>(null);
  const names = useChatNames();
  const fresh = !made.includes(id) && !chats.some((chat) => chat.id === id);
  useEffect(() => void shown.set(video.id, id), [video.id, id]);

  const send = useSteadyCallback(async (message: ChatMessage, settings?: FreshChatSettings) => {
    const { sessionId, ...rest } = message;
    const body = { ...rest, at: player.at() };
    if (creating.current?.id === sessionId) await creating.current.done;
    else if (fresh) {
      const done = api.startChat(video.id, { ...settings, ...body, sessionId });
      creating.current = { id: sessionId, done };
      try {
        await done;
      } catch (error) {
        creating.current = null;
        throw error;
      }
      forgetNext(video.id);
      setMade((now) => [...now, sessionId]);
      void refetch();
      return {};
    }
    return api.sendToChat(video.id, sessionId, body);
  });
  const go = useSteadyCallback((seconds: number) => player.seek(seconds));
  const until = video.duration ?? Infinity;
  const host = useMemo<ChatHost>(
    () => ({
      fresh,
      send,
      startMode: fullAccess,
      times: { until, go },
      empty: (
        <EmptyState className="px-2 py-8" icon={<MessageSquareText />} title="Ask about this video" description="The agent gets the video, the current time and what is said around it.">
          {SUGGESTIONS.map((line) => (
            <Button key={line} variant="outline" size="sm" onClick={(event) => {
                prefillChat(id, line);
                event.currentTarget.closest('aside')?.querySelector<HTMLElement>('[role="textbox"]')?.focus();
              }}
            >
              {line}
            </Button>
          ))}
        </EmptyState>
      ),
    }),
    [fresh, send, until, go, id],
  );

  const options = chats.map((chat, index) => ({ id: chat.id, title: names.get(chat.id)?.name || chat.title || `Chat ${chats.length - index}` }));
  return (
    <>
      {options.length > 0 && (
        <div className="flex shrink-0 items-center gap-1.5 border-b border-b-default px-3 py-1.5">
          <Select value={fresh ? '' : id} onValueChange={(next) => next && setId(next)}>
            <SelectTrigger aria-label="Chat" className="h-8 min-w-0 flex-1">
              <SelectValue placeholder="New chat" />
            </SelectTrigger>
            <SelectContent>
              {options.map((chat) => (
                <SelectItem key={chat.id} value={chat.id}>
                  {chat.title}
                </SelectItem>
              ))}
            </SelectContent>
          </Select>
          {!fresh && (
            <Tooltip label="Open in the Sift project">
              <Button asChild variant="ghost" size="icon" mode="icon" className="size-8" aria-label="Open in the Sift project">
                <Link href={`/project?id=${encodeURIComponent(project.id)}&tab=chat&chat=${encodeURIComponent(id)}`}>
                  <ExternalLink aria-hidden="true" />
                </Link>
              </Button>
            </Tooltip>
          )}
          <Button variant="outline" size="sm" disabled={fresh} onClick={() => {
              const next = nextChat(video.id);
              focusComposer(next);
              setId(next);
            }}
          >
            <MessageSquarePlus aria-hidden="true" />
            New chat
          </Button>
        </div>
      )}
      <ChatTab key={id} projectId={project.id} projectPath={project.path} openSessionId={id} host={host} />
    </>
  );
}

export function VideoChats({ player, video, takeFocus }: { player: Player; video: Video; takeFocus: () => boolean }) {
  const { data: status } = useStatus();
  const { data: chats, error, refetch } = useSynced(`sift:chats:${video.id}`, () => false, () => api.chats(video.id), null);
  if (error && !chats) return <ReadFailed className="m-3" what="Couldn’t load the chats." why={error.message} onRetry={refetch} />;
  if (!chats || !status) return <Loading />;
  return <Chats key={video.id} player={player} video={video} chats={chats} project={status.project} refetch={refetch} takeFocus={takeFocus} />;
}
