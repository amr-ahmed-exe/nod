import { reactionEmoji } from '../../shared/emoji';
import { uiText } from './chat-language';

const names: Record<string, () => string> = {
  '👍': () => uiText('reaction.thumbs_up'),
  '👎': () => uiText('reaction.thumbs_down'),
  '❤️': () => uiText('reaction.red_heart'),
  '😂': () => uiText('reaction.tears_of_joy'),
  '🎉': () => uiText('reaction.party_popper'),
  '😮': () => uiText('reaction.open_mouth'),
  '🙏': () => uiText('reaction.folded_hands'),
};

export function reactionName(value: string) {
  const emoji = reactionEmoji(value);
  return names[emoji]?.() ?? emoji;
}

export function nextReaction(current: string | null, selected: string) {
  return current && reactionEmoji(current) === reactionEmoji(selected) ? null : selected;
}
