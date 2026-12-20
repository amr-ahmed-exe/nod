import type { CredentialInput } from '../../ports/computer.ts';

export interface CredentialField {
  selector: string;
  value: string;
  code: boolean;
  role: 'username' | 'password' | 'code';
}

export function credentialFields(input: CredentialInput): CredentialField[] {
  const kind = input.kind ?? 'password';
  const value =
    kind === 'identifier' ? input.username : kind === 'otp' ? input.code : input.password;
  if (!value) throw new Error('A valid credential value is required.');
  const target = (kind === 'identifier' ? input.usernameSelector : input.passwordSelector) ?? '';
  const role: CredentialField['role'] =
    kind === 'identifier' ? 'username' : kind === 'otp' ? 'code' : 'password';
  const characters = Array.from(value);
  if (
    Array.isArray(target) &&
    (kind !== 'otp' ||
      target.length !== characters.length ||
      target.some((selector) => !/^@e\d+$/.test(selector)) ||
      new Set(target).size !== target.length)
  )
    throw new Error('Choose one distinct field for each code character, in code order.');
  const fields = [
    ...(kind === 'password' && input.username && input.usernameSelector
      ? [
          {
            selector: input.usernameSelector,
            value: input.username,
            code: false,
            role: 'username' as const,
          },
        ]
      : []),
    ...(Array.isArray(target)
      ? target.map((selector, index) => ({
          selector,
          value: characters[index]!,
          code: false,
          role,
        }))
      : [{ selector: target, value, code: kind === 'otp', role }]),
  ];
  for (const { selector } of fields)
    if (
      !selector ||
      selector.length > 500 ||
      (/^[\s@-]/.test(selector) && !/^@e\d+$/.test(selector)) ||
      selector.includes('\0')
    )
      throw new Error('Secure entry requires a page field selector or browser reference.');
  return fields;
}
