import 'package:caney/look.dart';
import 'package:caney/markdown.dart';
import 'package:coqui_acp_chat/coqui_acp_chat.dart';
import 'package:material_ui/material_ui.dart';
import 'package:flutter/services.dart';

import 'entry.dart';
import 'look.dart';
import 'renderers.dart';
import 'selection.dart';
import 'tools.dart';

/// Markdown from an agent, which is untrusted, drawn by caney's [MarkdownView] in the look in use: nothing in it is fetched, HTML is
/// the text it is, a picture is its words, and a press on a link shows the whole address, which only a second press opens.
///
/// A host adds to it without a fork, in caney's own types (`package:caney/markdown.dart`, `package:caney/code.dart`). [code],
/// [picture] and [words] are the same objects from build to build: another one builds every block again.
class AgentMarkdown extends StatelessWidget {
  const AgentMarkdown({
    super.key,
    required this.text,
    this.onTapLink,
    this.followsAlso,
    this.onFile,
    this.onNetworkFile,
    this.opensLinks = true,
    this.picture,
    this.code,
    this.words = const [],
    this.softLineBreak = false,
  });

  final String text;

  /// What a press on a link does, in the press itself: called for `http`, `https` and `mailto`, what [followsAlso] takes and the
  /// addresses of [words]. The whole address is shown for every other, and for all of them when null.
  final MarkdownLinkPress? onTapLink;

  /// Which other addresses [onTapLink] is called for, a relative path or a scheme of the host's; its answer is the only check of
  /// those. Never asked about `javascript:`, `data:`, `file:` and the others caney bars.
  final bool Function(String address)? followsAlso;

  /// What a press on a link to a file of this computer does, with its path; the address is only shown when null. A stranger wrote the
  /// path: check that it is a file in a folder the host means to show, and never run it.
  final MarkdownFilePress? onFile;

  /// The same for a file of another computer, its path beginning with two backslashes and the computer's name. Even a look at such
  /// a path may sign the person in there: show it, and touch it only at their word. The address is only shown when null.
  final MarkdownFilePress? onNetworkFile;

  /// False for a text whose addresses may be read and copied but never opened, however the link is pressed: [onTapLink] is then
  /// called for [words] and what [followsAlso] takes only. A [picture] that fetches an address the text names still sends it out.
  final bool opensLinks;

  /// Draws a picture by the host's leave; null, or null answered, leaves its words.
  final MarkdownPicture? picture;

  /// Colours a code block, as `codeColours()` does; plain when null.
  final MarkdownCode? code;

  /// The host's own words that become links, such as a reference to one of its records.
  final List<MarkdownWords> words;

  /// Whether a line break inside a paragraph stays a line break.
  final bool softLineBreak;

  @override
  Widget build(BuildContext context) {
    final look = context.chatLook;
    final theme = Theme.of(context);
    // caney draws with its own tokens, and shows a link's address in a dialog that takes the theme from here.
    final tokens = LookTokens.of(context).copyWith(
      bg: look.bg,
      surface: look.code,
      raised: look.raised,
      border: look.border,
      text: look.text,
      muted: look.muted,
      accent: look.accent,
      success: look.success,
      warning: look.warning,
      danger: look.danger,
      radius: look.radius,
      controlRadius: look.radius / 2,
    );
    return Theme(
      data: theme.copyWith(extensions: [...theme.extensions.values, tokens]),
      // The conversation's own selection takes this text in, so it is not a selection of its own.
      child: SelectionBlock(
        child: MarkdownView(
          text,
          onLink: onTapLink,
          followsAlso: followsAlso,
          onFile: onFile,
          onNetworkFile: onNetworkFile,
          opensLinks: opensLinks,
          picture: picture,
          code: code,
          words: words,
          lineBreaks: softLineBreak,
          style: MarkdownStyle(
            body: TextStyle(fontSize: look.bodySize, height: 1.45),
            code: TextStyle(fontFamily: look.codeFont, fontSize: look.bodySize - 1, height: 1.35),
          ),
        ),
      ),
    );
  }
}

/// One entry of a conversation, drawn by its kind and the look in use. A host's [ChatRenderers.entry] renderers see it first.
class TranscriptEntry extends StatelessWidget {
  const TranscriptEntry({super.key, required this.entry, this.streaming = false});

  final ChatEntryData entry;
  final bool streaming;

  @override
  Widget build(BuildContext context) {
    final look = context.chatLook;
    final renderers = ChatScope.renderersOf(context);
    final body = renderers.drawEntry(context, entry) ?? _own(context, look, renderers);
    final toTheRight = entry.role == MessageRole.user && look.userToTheRight;
    return look.column(
      Padding(padding: EdgeInsets.only(bottom: look.gap), child: body),
      toTheRight: toTheRight,
      wide: renderers.wide?.call(entry) ?? false,
    );
  }

  Widget _own(BuildContext context, ChatLook look, ChatRenderers renderers) {
    final tool = entry.tool;
    final compaction = entry.compaction;
    return switch (entry.role) {
      MessageRole.tool => tool == null ? const SizedBox.shrink() : ToolEntry(tool: tool),
      MessageRole.thought => Thought(text: entry.text, initiallyExpanded: streaming),
      MessageRole.compaction => compaction == null ? const SizedBox.shrink() : CompactionView(compaction: compaction),
      MessageRole.agent => MessageBox(
        color: look.agent,
        inBubble: look.agentInBubble,
        copy: entry.text,
        child: AgentMarkdown(text: entry.text),
      ),
      MessageRole.user => MessageBox(
        color: look.user,
        inBubble: look.userPrefix == null,
        copy: entry.text,
        child: Text(
          '${look.userPrefix ?? ''}${entry.text}',
          style: TextStyle(fontSize: look.bodySize, height: 1.45, color: look.userPrefix == null ? null : look.accent),
        ),
      ),
      MessageRole.notice => MessageBox(
        color: look.notice,
        child: Text(entry.text, style: TextStyle(fontSize: look.bodySize - 2, color: look.muted, height: 1.45)),
      ),
    };
  }
}

/// What a message sits in: a bubble, or the page, with a button that copies it.
class MessageBox extends StatelessWidget {
  const MessageBox({super.key, required this.color, required this.child, this.inBubble = true, this.copy});

  final Color color;
  final bool inBubble;
  final Widget child;

  /// What its copy button copies; none without.
  final String? copy;

  @override
  Widget build(BuildContext context) {
    final look = context.chatLook;
    final body = !inBubble
        ? child
        : Container(
            padding: EdgeInsets.symmetric(horizontal: look.padding + 2, vertical: look.padding - 2),
            decoration: BoxDecoration(
              color: color,
              border: look.bubbleBorder == null ? null : Border.all(color: look.bubbleBorder!),
              borderRadius: BorderRadius.circular(look.radius),
            ),
            child: child,
          );
    if (copy == null) return body;
    return Column(crossAxisAlignment: CrossAxisAlignment.end, mainAxisSize: MainAxisSize.min, children: [
      body,
      CopyButton(text: copy!, tooltip: 'Copy message'),
    ]);
  }
}

/// Copies [text] as it is, and says so.
class CopyButton extends StatelessWidget {
  const CopyButton({super.key, required this.text, this.tooltip = 'Copy'});

  final String text;
  final String tooltip;

  @override
  Widget build(BuildContext context) => SelectionContainer.disabled(
    child: IconButton(
      tooltip: tooltip,
      iconSize: 15,
      visualDensity: VisualDensity.compact,
      color: context.chatLook.muted,
      onPressed: () async {
        await Clipboard.setData(ClipboardData(text: text));
        if (context.mounted) {
          ScaffoldMessenger.maybeOf(context)?.showSnackBar(const SnackBar(content: Text('Copied'), duration: Duration(seconds: 1)));
        }
      },
      icon: const Icon(Icons.copy_rounded),
    ),
  );
}

/// An agent's thinking, kept out of the way until asked for, or open while streaming.
class Thought extends StatelessWidget {
  const Thought({super.key, required this.text, this.initiallyExpanded = false});

  final String text;
  final bool initiallyExpanded;

  @override
  Widget build(BuildContext context) {
    final look = context.chatLook;
    return Theme(
      data: Theme.of(context).copyWith(dividerColor: Colors.transparent),
      child: ExpansionTile(
        initiallyExpanded: initiallyExpanded,
        dense: true,
        tilePadding: EdgeInsets.zero,
        leading: Icon(Icons.psychology_outlined, size: 18, color: look.muted),
        title: Text('Thinking', style: TextStyle(color: look.muted, fontSize: look.bodySize - 2)),
        children: [
          Align(
            alignment: Alignment.centerLeft,
            child: Text(text, style: TextStyle(color: look.muted, fontSize: look.bodySize - 1, height: 1.4)),
          ),
        ],
      ),
    );
  }
}

/// The agent making room in its context. What it kept, its summary, is folded away like a thought.
class CompactionView extends StatelessWidget {
  const CompactionView({super.key, required this.compaction});

  final Compaction compaction;

  @override
  Widget build(BuildContext context) {
    final look = context.chatLook;
    final said = switch (compaction.status) {
      CompactionStatus.running => 'Compacting the context…',
      CompactionStatus.done => 'Context compacted',
      CompactionStatus.failed => 'Compacting the context failed${compaction.error == null ? '' : ': ${compaction.error}'}',
      CompactionStatus.cancelled => 'Compacting the context was stopped',
    };
    final icon = Icon(Icons.compress, size: 18, color: look.muted);
    final title = Text(said, style: TextStyle(color: look.muted, fontSize: look.bodySize - 2));
    if (compaction.summary.isEmpty) {
      return Padding(
        padding: const EdgeInsets.symmetric(vertical: 8),
        child: Row(children: [icon, const SizedBox(width: 16), Expanded(child: title)]),
      );
    }
    return Theme(
      data: Theme.of(context).copyWith(dividerColor: Colors.transparent),
      child: ExpansionTile(
        dense: true,
        tilePadding: EdgeInsets.zero,
        leading: icon,
        title: title,
        children: [
          Align(
            alignment: Alignment.centerLeft,
            child: Text(compaction.summary, style: TextStyle(color: look.muted, fontSize: look.bodySize - 1, height: 1.4)),
          ),
        ],
      ),
    );
  }
}

/// A conversation's text in reading order, as copying all of it gives it: each message, notice and tool by what it shows,
/// and a folded thought or summary by its heading.
String conversationText(Iterable<ChatEntryData> entries) => [
  for (final entry in entries)
    switch (entry.role) {
      MessageRole.agent => plainMarkdown(entry.text),
      MessageRole.user || MessageRole.notice => entry.text,
      MessageRole.thought => 'Thinking',
      MessageRole.tool => entry.tool?.title ?? '',
      MessageRole.compaction => 'Context compacted',
    },
].where((text) => text.isNotEmpty).join('\n\n');
