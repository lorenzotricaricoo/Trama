import { Button, type ButtonProps } from 'react-aria-components';
import type { IconProps } from '@phosphor-icons/react/dist/lib/types';
import type { Icon } from './icons';

/**
 * A compact icon-only React Aria button (`icon-btn` + optional class suffix) with a Phosphor
 * icon inside. Replaces the repetitive `<Button className="icon-btn …"><Icon/></Button>` markup
 * duplicated across the app, keeping the exact class name(s)/suffixes and accessible name each
 * site rendered.
 *
 * Examples:
 *   <IconButton icon={XIcon} label={t('notice-close')} onPress={onDismiss} />
 *   <IconButton icon={TrashIcon} label={t('settings-provider-remove', …)} onPress={…} />
 *   <IconButton icon={XIcon} label={…} className="nt-cx" onPress={…} />
 */
type IconButtonProps = Omit<ButtonProps, 'children' | 'className'> & {
  /** The Phosphor icon to render inside the button. */
  icon: Icon;
  /** The accessible label of the button (rendered as `aria-label`). */
  label: string;
  /** Extra classes appended after the `icon-btn` base class (e.g. `nt-cx`). */
  className?: string;
  /** Optional icon size (defaults to the icon's own default). */
  size?: IconProps['size'];
  /** Optional icon weight (defaults to the icon's own default). */
  weight?: IconProps['weight'];
};

export function IconButton({
  icon: IconComp,
  label,
  className,
  size,
  weight,
  ...props
}: IconButtonProps) {
  return (
    <Button
      className={className ? `icon-btn ${className}` : 'icon-btn'}
      aria-label={label}
      {...props}
    >
      <IconComp aria-hidden size={size} weight={weight} />
    </Button>
  );
}
