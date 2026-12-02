# Copy Emoji Markdown

Adds *Copy emoji markup* to the right-click menu of emoji picker cells and reaction chips. Custom emoji copy as `<:name:id>` (picker entries keep the animated `<a:name:id>` form), standard emoji copy as the character. Emoji inside messages already have *Copy emoji*, which copies the same markup.

Requires the `interface_tweaks` permission and a Serein build that supports the
`copy_emoji_markup` tweak (Preview). The plugin's activation turns the tweak on; disabling the
plugin turns it off. It reads no messages, makes no requests and stores nothing.

Written for Serein from scratch after the Vencord/Equicord plugin of the same name;
no upstream code is used.
