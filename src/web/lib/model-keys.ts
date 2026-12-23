import { modelProviderNames, usesServerAddress, type ModelProvider } from '../../shared/models';
import { uiText } from './chat-language';

const keyFormats: { prefix: string; providers: ModelProvider[]; name?: string }[] = [
  { prefix: 'sk-ant-', providers: ['anthropic'] },
  { prefix: 'sk-or-', providers: ['openrouter'] },
  { prefix: 'sk-proj-', providers: ['openai'] },
  { prefix: 'AIza', providers: ['google', 'google-vertex'], name: 'Google' },
  { prefix: 'ABSK', providers: ['amazon-bedrock'] },
  { prefix: 'bedrock-api-key-', providers: ['amazon-bedrock'] },
  { prefix: 'gsk_', providers: ['groq'] },
  { prefix: 'hf_', providers: ['huggingface'] },
  { prefix: 'xai-', providers: ['xai'] },
];

export function modelKeyError(provider: ModelProvider, key: string) {
  const value = key.trim();
  const server = usesServerAddress(provider);
  if (!server && (value.length < 8 || value.length > 32000)) return uiText('key.paste_complete');
  if (/[\s\x00-\x1f\x7f-\x9f]/.test(value)) return uiText('key.no_spaces');
  if (server) return;
  const format = keyFormats.find(({ prefix }) => value.startsWith(prefix));
  if (format && value.length < format.prefix.length + 8) return uiText('key.paste_complete');
  if (format && !format.providers.includes(provider)) {
    const name = format.name ?? modelProviderNames[format.providers[0]!];
    return uiText('key.wrong_provider', { name, provider: modelProviderNames[provider] });
  }
}
