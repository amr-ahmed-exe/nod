import { useSyncExternalStore } from 'react';
import Picker, { Categories, EmojiStyle, Theme } from 'emoji-picker-react';
import { Flag, Gamepad2, Heart, Leaf, Lightbulb, Plane, Smile, Utensils } from './icons';
import { currentTheme, isDarkTheme, subscribeTheme } from '../lib/theme';
import { uiText, useInterfaceLanguage } from '../lib/chat-language';

const EmojiPicker = (Picker as typeof Picker & { default?: typeof Picker }).default ?? Picker;
const categoryIcons = {
  [Categories.SMILEYS_PEOPLE]: <Smile size={18} aria-hidden="true" />,
  [Categories.ANIMALS_NATURE]: <Leaf size={18} aria-hidden="true" />,
  [Categories.FOOD_DRINK]: <Utensils size={18} aria-hidden="true" />,
  [Categories.TRAVEL_PLACES]: <Plane size={18} aria-hidden="true" />,
  [Categories.ACTIVITIES]: <Gamepad2 size={18} aria-hidden="true" />,
  [Categories.OBJECTS]: <Lightbulb size={18} aria-hidden="true" />,
  [Categories.SYMBOLS]: <Heart size={18} aria-hidden="true" />,
  [Categories.FLAGS]: <Flag size={18} aria-hidden="true" />,
};
export default function EmojiCatalog({
  onSelect,
  autoFocus = true,
  skinTones = true,
}: {
  onSelect(emoji: string, name: string): void;
  autoFocus?: boolean;
  skinTones?: boolean;
}) {
  useInterfaceLanguage();
  const theme = useSyncExternalStore(subscribeTheme, currentTheme, () => 'light' as const);
  return (
    <EmojiPicker
      emojiStyle={EmojiStyle.NATIVE}
      theme={isDarkTheme(theme) ? Theme.DARK : Theme.LIGHT}
      width="100%"
      height="100%"
      categoryIcons={categoryIcons}
      autoFocusSearch={autoFocus}
      skinTonesDisabled={!skinTones}
      searchPlaceholder={uiText('emoji.search')}
      previewConfig={{ showPreview: false }}
      categories={[
        { category: Categories.SMILEYS_PEOPLE, name: uiText('emoji.smileys') },
        { category: Categories.ANIMALS_NATURE, name: uiText('emoji.animals') },
        { category: Categories.FOOD_DRINK, name: uiText('emoji.food') },
        { category: Categories.TRAVEL_PLACES, name: uiText('emoji.travel') },
        { category: Categories.ACTIVITIES, name: uiText('emoji.activities') },
        { category: Categories.OBJECTS, name: uiText('emoji.objects') },
        { category: Categories.SYMBOLS, name: uiText('emoji.symbols') },
        { category: Categories.FLAGS, name: uiText('emoji.flags') },
      ]}
      onEmojiClick={(selection) => {
        if (!selection.isCustom)
          onSelect(selection.emoji, selection.names.at(-1) ?? selection.emoji);
      }}
    />
  );
}
