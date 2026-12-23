import { reactionEmoji } from '../../shared/emoji';
import { uiText } from './chat-language';

const names: Record<string, () => string> = {
  '👍': () => uiText('reaction.thumbs_2'),
  '👎': () => uiText('reaction.thumbs'),
  '❤️': () => uiText('reaction.red'),
  '😂': () => uiText('reaction.tears_of'),
  '🎉': () => uiText('reaction.party'),
  '😮': () => uiText('reaction.open'),
  '🙏': () => uiText('reaction.folded'),
};

export function reactionName(value: string) {
  const emoji = reactionEmoji(value);
  return names[emoji]?.() ?? emoji;
}

export function nextReaction(current: string | null, selected: string) {
  return current && reactionEmoji(current) === reactionEmoji(selected) ? null : selected;
}
