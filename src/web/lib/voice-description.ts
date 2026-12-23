import type { SpeechVoice } from '../../shared/speech';
import { currentInterfaceLanguage, uiText } from './chat-language';

const tones: Record<string, () => string> = {
  Multilingual: () => uiText('common.multilingual'),
  'Calm and grounded': () => uiText('voice.tone_7'),
  'Clear and engaging': () => uiText('voice.tone_3'),
  'Clear and natural': () => uiText('voice.tone_4'),
  'Deep and reassuring': () => uiText('voice.tone_8'),
  'Gentle and thoughtful': () => uiText('voice.tone_5'),
  'Warm and conversational': () => uiText('voice.tone'),
  'Warm and expressive': () => uiText('voice.tone_2'),
  'Warm and friendly': () => uiText('voice.tone_6'),
};

export function voiceDescription({ description, language }: SpeechVoice) {
  if (Object.hasOwn(tones, description)) return tones[description]!();
  if (!language) return description;
  return (
    new Intl.DisplayNames([currentInterfaceLanguage()], { type: 'language' }).of(language) ??
    description
  );
}
