import type { ComponentProps, ReactNode } from 'react';
import { Button, Menu, MenuTrigger, Popover, type MenuProps } from 'react-aria-components';
import { Hint } from './Hint';
import { DotsThreeIcon, type Icon } from './icons';
import './controls.css';

/**
 * A trigger button that opens a menu: the "…" button of an action, a page, a source, or the
 * *Add project* chip of a source's links. It wraps the repetitive React Aria scaffolding of a
 * menu — `MenuTrigger`, the `Button`, the `Popover` and the `Menu` — so call sites only supply
 * the button's label and the `MenuItem`s (their actions, keys and text). The popover is a
 * `set-popover`, opened where `placement` says, and the menu a `set-listbox`.
 */
export function MenuButton<T>({
  icon: IconComp = DotsThreeIcon,
  ariaLabel,
  hint,
  buttonClassName = 'icon-btn',
  buttonLabel,
  popoverClassName = '',
  placement = 'bottom end',
  menuClassName = '',
  menuProps,
  children,
}: {
  /** The icon of the trigger button (a `DotsThreeIcon` by default). */
  icon?: Icon;
  /** The accessible label of the trigger button, and of many menus. */
  ariaLabel: string;
  /** A tooltip on hover, with the same label (some menus show one, some don't). */
  hint?: string;
  /** The class of the trigger button: an `icon-btn` by default, or a `chip` for the *Add project*. */
  buttonClassName?: string;
  /** Optional text after the icon (an `Add project` chip labels itself in empty links). */
  buttonLabel?: ReactNode;
  /** Extra classes for the `set-popover`, e.g. `pj-menu-pop` or `sk-pop`. */
  popoverClassName?: string;
  /** Where the popover opens: `bottom end` by default (`bottom start` for the *Add project* chip). */
  placement?: ComponentProps<typeof Popover>['placement'];
  /** Extra classes for the `set-listbox`. */
  menuClassName?: string;
  /** The `Menu`'s own props — `onAction`, `disabledKeys`, `items`, `aria-label`… */
  menuProps?: Omit<MenuProps<T>, 'className' | 'children'>;
  /** The `MenuItem`s; static for a fixed menu or a render function over `menuProps.items`. */
  children?: MenuProps<T>['children'];
}) {
  const button = (
    <Button className={buttonClassName} aria-label={ariaLabel}>
      <IconComp aria-hidden />
      {buttonLabel}
    </Button>
  );
  return (
    <MenuTrigger>
      {hint !== undefined ? (
        <Hint label={hint} placement="bottom">
          {button}
        </Hint>
      ) : (
        button
      )}
      <Popover
        className={popoverClassName ? `set-popover ${popoverClassName}` : 'set-popover'}
        placement={placement}
      >
        <Menu
          className={menuClassName ? `set-listbox ${menuClassName}` : 'set-listbox'}
          {...menuProps}
        >
          {children}
        </Menu>
      </Popover>
    </MenuTrigger>
  );
}
