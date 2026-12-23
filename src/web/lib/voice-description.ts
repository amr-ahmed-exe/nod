import type { SpeechVoice } from '../../shared/speech';
import { currentInterfaceLanguage, uiText } from './chat-language';

const tones: Record<string, () => string> = {
  Multilingual: () => uiText('common.multilingual'),
  'Calm and grounded': () => uiText('voice.tone_calm'),
  'Clear and engaging': () => uiText('voice.tone_engaging'),
  'Clear and natural': () => uiText('voice.tone_natural'),
  'Deep and reassuring': () => uiText('voice.tone_deep'),
  'Gentle and thoughtful': () => uiText('voice.tone_gentle'),
  'Warm and conversational': () => uiText('voice.tone_conversational'),
  'Warm and expressive': () => uiText('voice.tone_expressive'),
  'Warm and friendly': () => uiText('voice.tone_friendly'),
};

export function voiceDescription({ description, language }: SpeechVoice) {
  if (Object.hasOwn(tones, description)) return tones[description]!();
  if (!language) return description;
  return (
    new Intl.DisplayNames([currentInterfaceLanguage()], { type: 'language' }).of(language) ??
    description
  );
}
