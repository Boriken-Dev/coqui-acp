// The dialog that adds an account, signs in to one again, and shows a sign-in under way.

import 'dart:async';

import 'package:caney/shell.dart' show ShellDialog, confirmRemoval, showShellDialog;
import 'package:coqui_acp_chat/accounts.dart';
import 'package:coqui_acp_chat/coqui_acp_chat.dart' show reasonOf;
import 'package:material_ui/material_ui.dart';

import '../cards.dart' show plainText, shortLine;
import '../look.dart';
import 'form.dart';
import 'options.dart';
import 'panel.dart';
import 'words.dart';

/// Shows [AccountDialog] in caney's dialog: in the middle of the window, or a sheet in a narrow one. Completes with the account's
/// name once a sign-in shown in it succeeded and the person closed it, else null.
///
/// Escape, Back or a press outside leaves it, but not: while a sign-in runs that the host does not keep
/// ([SignInHost.keepsSignIns]); and with something written, only after the person says to discard it.
Future<String?> showAccountDialog(
  BuildContext context, {
  required SignInHost host,
  AccountOptions options = const AccountOptions(),
  bool away = false,
  String? provider,
  AccountAgain? again,
  String? method,
  SignIn? signIn,
}) {
  final dialog = GlobalKey<_AccountDialogState>();
  return showShellDialog<String>(
    context,
    dismissible: (_) => dialog.currentState?._mayDismiss() ?? true,
    builder: (_) => AccountDialog(key: dialog, host: host, options: options, away: away, provider: provider, again: again, method: method, signIn: signIn),
  );
}

/// The content of [showAccountDialog]: choose the provider and a name, then one of its methods, then what that method asks, then
/// follow the sign-in. An app that shows it in a dialog of its own uses caney's `showShellDialog`.
///
/// It ends by `Navigator.pop`. One that leaves the tree while a sign-in runs that the host does not keep cancels it.
class AccountDialog extends StatefulWidget {
  const AccountDialog({
    super.key,
    required this.host,
    this.options = const AccountOptions(),
    this.away = false,
    this.provider,
    this.again,
    this.method,
    this.signIn,
  });

  final SignInHost host;
  final AccountOptions options;

  /// The person is not at the machine the sign-in runs on: a method that is not `remote` is shown with why it cannot be used.
  final bool away;

  /// The provider chosen as it opens, by id; the host's first when null.
  final String? provider;

  /// Sign in to this account again, in place of adding one.
  final AccountAgain? again;

  /// The method chosen as it opens, by id. With [again], one that can be used and asks nothing first is begun at once.
  final String? method;

  /// Show this sign-in, in place of starting one.
  final SignIn? signIn;

  @override
  State<AccountDialog> createState() => _AccountDialogState();
}

class _AccountDialogState extends State<AccountDialog> {
  final _name = TextEditingController();
  String _suggested = '';
  List<AccountProviderInfo>? _providers;
  String? _providersProblem;
  AccountProviderInfo? _provider, _first;
  AccountCatalog? _catalog;
  String? _catalogProblem;

  /// Which request for a catalog is the latest: an answer to an earlier one is dropped.
  int _turn = 0;
  List<SignIn> _underWay = const [];
  String? _method;

  /// The method whose own form is shown, and what it has been given.
  LoginMethodInfo? _asking;
  Map<String, Object?>? _given;

  /// What stands under More of the chosen method's optional inputs; null while it cannot be sent.
  Map<String, Object?>? _extra = const {};
  String? _problem;
  SignIn? _signIn;

  AccountWords get _words => widget.options.words ?? AccountWords.of(context);

  @override
  void initState() {
    super.initState();
    if (widget.signIn case final signIn?) {
      _watch(signIn);
    } else {
      unawaited(_load());
    }
  }

  @override
  void dispose() {
    final signIn = _signIn;
    signIn?.removeListener(_changed);
    // Not from inside the tree's own teardown: the app's listeners may draw.
    if (signIn != null && signIn.running && !widget.host.keepsSignIns) scheduleMicrotask(signIn.cancel);
    _name.dispose();
    super.dispose();
  }

  Future<void> _load() async {
    final List<AccountProviderInfo> providers;
    try {
      providers = await widget.host.providers();
    } on Object catch (error) {
      if (mounted) setState(() => _providersProblem = reasonOf(error));
      return;
    }
    var underWay = const <SignIn>[];
    try {
      underWay = await widget.host.underWay();
    } on Object {
      // A host that cannot say has none to pick up.
    }
    if (!mounted) return;
    final again = widget.again;
    if (again != null) {
      bool same(SignIn each) =>
          again.key != null && each.key != null ? each.key == again.key : each.provider == again.provider && each.name == again.name;
      final running = underWay.where((each) => each.running && same(each)).firstOrNull;
      if (running != null) return setState(() => _watch(running));
    }
    final wanted = again?.provider ?? widget.provider;
    final chosen = providers.where((each) => each.id == wanted).firstOrNull;
    setState(() {
      _providers = providers;
      _underWay = underWay;
      // An account of a provider the host no longer lists can still be asked how it signs in. Adding, one that cannot be used
      // is not chosen.
      _provider = _first = again != null
          ? chosen ?? AccountProviderInfo(id: again.provider, title: again.provider)
          : [?chosen, ...providers].where((each) => each.unavailable == null).firstOrNull;
      if (_provider != null && again == null) _suggest();
    });
    if (_provider != null && _provider!.unavailable == null) unawaited(_loadCatalog());
  }

  Future<void> _loadCatalog({String? restoredMethod}) async {
    final turn = ++_turn;
    setState(() {
      _catalog = null;
      _catalogProblem = null;
      _method = null;
      _extra = const {};
      _problem = null;
    });
    final AccountCatalog catalog;
    try {
      catalog = await widget.host.catalog(_provider!.id);
    } on Object catch (error) {
      if (mounted && turn == _turn) setState(() => _catalogProblem = reasonOf(error));
      return;
    }
    if (!mounted || turn != _turn) return;
    final offered = _offered(catalog).where(_usable).toList();
    final wanted = offered.where((each) => each.id == (restoredMethod ?? widget.method)).firstOrNull;
    setState(() {
      _catalog = catalog;
      final preferred = catalog.preferred(away: widget.away);
      final shown = widget.again != null ? null : offered.where((each) => each.id == preferred?.id).firstOrNull;
      _method = (wanted ?? shown ?? offered.firstOrNull)?.id;
    });
    if (restoredMethod == null && widget.again != null && wanted != null && wanted.inputFields.isEmpty) _begin(wanted, const {});
  }

  /// The methods for this dialog: signing in again, only those that make an account of its kind.
  List<LoginMethodInfo> _offered(AccountCatalog catalog) {
    final kind = widget.again?.kind;
    return [for (final each in catalog.logins) if (kind == null || each.produces == kind) each];
  }

  bool _reachable(LoginMethodInfo method) => !widget.away || method.remote;

  bool _usable(LoginMethodInfo method) => method.unavailable == null && _reachable(method);

  bool _taken(String name) => (widget.options.taken?.call(name) ?? false) || _underWay.any((each) => each.running && each.name == name);

  void _suggest() {
    final base = widget.options.suggestName?.call(_provider!) ?? _provider!.id;
    var name = base, n = 2;
    while (_taken(name)) {
      name = '$base-${n++}';
    }
    _name.text = _suggested = name;
  }

  String? get _nameProblem {
    if (widget.again != null) return null;
    // The host says what a name may hold, in its own words, when it refuses one.
    if (_name.text.trim().isEmpty) return _words.nameMissing;
    return _taken(_name.text) ? _words.nameTaken : null;
  }

  LoginMethodInfo? get _chosen => _method == null ? null : _catalog?.login(_method!);

  bool get _canStart {
    final method = _chosen;
    return method != null && _usable(method) && _nameProblem == null && (!_allOptional(method) || _extra != null);
  }

  /// Whether everything [method] asks before it runs may be left out: it is asked under More, not in a step of its own.
  bool _allOptional(LoginMethodInfo method) {
    final required = method.inputs['required'];
    return method.inputFields.isNotEmpty && (required is! List || required.isEmpty);
  }

  void _start() {
    final method = _chosen;
    if (method == null || !_canStart) return;
    // A secret is asked in the sealed form once the sign-in runs, never in a form that runs before it: refuse rather than drop it.
    if (asksSecret(method.inputs)) return setState(() => _problem = _words.asksSecretFirst(shortLine(method.title) ?? method.id));
    if (_allOptional(method)) return _begin(method, _extra!);
    if (method.inputFields.isNotEmpty) {
      return setState(() {
        _asking = method;
        _given = null;
        _problem = null;
      });
    }
    _begin(method, const {});
  }

  void _begin(LoginMethodInfo method, Map<String, Object?> inputs) {
    final again = widget.again;
    try {
      final signIn = widget.host.begin(
        provider: _provider!.id,
        name: again?.name ?? _name.text,
        method: method.id,
        inputs: inputs,
        again: again != null,
        key: again?.key,
      );
      setState(() {
        _asking = null;
        _problem = null;
        _watch(signIn);
      });
    } on Object catch (error) {
      setState(() => _problem = _words.beginFailed(reasonOf(error)));
    }
  }

  void _watch(SignIn signIn) {
    _signIn?.removeListener(_changed);
    _signIn = signIn..addListener(_changed);
  }

  void _changed() {
    if (mounted) setState(() {});
  }

  bool get _written =>
      widget.again == null &&
      _signIn == null &&
      (_asking != null || _extra?.isNotEmpty == true || _name.text != _suggested || _provider?.id != _first?.id);

  bool _mayDismiss() {
    final signIn = _signIn;
    if (signIn != null) {
      if (signIn.running) return widget.host.keepsSignIns;
      // One that succeeded is answered with its account however the dialog is left.
      Navigator.of(context).pop(signIn.account);
      return false;
    }
    if (!_written) return true;
    unawaited(_discard());
    return false;
  }

  Future<void> _discard() async {
    final words = _words;
    final discard = await confirmRemoval(context, title: words.discardTitle, action: words.discard, body: words.discardBody, keep: words.keep);
    if (discard && mounted) Navigator.of(context).pop();
  }

  @override
  Widget build(BuildContext context) {
    final words = _words;
    final signIn = _signIn, asking = _asking, again = widget.again;
    final name = signIn != null ? (signIn.again ? signIn.name : null) : again?.name;
    final title = name != null
        ? words.signInTo(shortLine(name) ?? '')
        : asking != null && signIn == null
        ? shortLine(asking.title) ?? asking.id
        : words.addAccount;
    return ShellDialog(
      key: const Key('account-dialog'),
      title: title,
      body: signIn != null
          ? SignInPanel(signIn: signIn, options: widget.options)
          : asking != null
          ? _inputs(context, asking, words)
          : _choose(context, words),
      actions: signIn != null ? _runningActions(signIn, words) : _chooseActions(asking, words),
    );
  }

  Widget _inputs(BuildContext context, LoginMethodInfo method, AccountWords words) {
    void given(Map<String, Object?>? values) {
      if (mounted && identical(_asking, method)) setState(() => _given = values);
    }

    return Column(mainAxisSize: MainAxisSize.min, crossAxisAlignment: CrossAxisAlignment.stretch, children: [
      if (method.description.isNotEmpty) Text(plainText(method.description)),
      widget.options.inputs?.call(context, method, given) ??
          AccountForm(key: ObjectKey(method), schema: method.inputs, words: words.fields, onChanged: given),
      if (_problem != null) Padding(padding: const EdgeInsets.only(top: 8), child: _error(context, _problem!)),
    ]);
  }

  Widget _error(BuildContext context, String text, {Key? key}) => Semantics(
    liveRegion: true,
    child: Text(text, key: key, style: TextStyle(color: Theme.of(context).colorScheme.error)),
  );

  static const _spinner = Padding(padding: EdgeInsets.all(12), child: Center(child: CircularProgressIndicator()));

  Widget _choose(BuildContext context, AccountWords words) {
    final again = widget.again, providers = _providers, provider = _provider;
    if (_providersProblem case final problem?) return _error(context, words.providersFailed(problem), key: const Key('account-providers-problem'));
    if (providers == null) return _spinner;
    final running = [if (again == null) for (final each in _underWay) if (each.running) each];
    return Column(mainAxisSize: MainAxisSize.min, crossAxisAlignment: CrossAxisAlignment.stretch, children: [
      if (running.isNotEmpty) ...[
        Text(words.underWay, style: Theme.of(context).textTheme.labelLarge),
        for (final each in running)
          // Two accounts may share a name, so the row's key by name is not what tells the rows apart.
          KeyedSubtree(
            key: ObjectKey(each),
            child: ListTile(
              key: Key('under-way ${each.name}'),
              contentPadding: EdgeInsets.zero,
              dense: true,
              title: Text(words.signingIn(shortLine(each.name) ?? '')),
              trailing: TextButton(onPressed: () => setState(() => _watch(each)), child: Text(words.show)),
            ),
          ),
        const Divider(),
        const SizedBox(height: 8),
      ],
      if (provider == null) ...[
        if (providers.isEmpty) Text(words.noProviders),
        // None can be used: each is listed with why.
        for (final each in providers) _unavailableProvider(context, each),
      ] else if (provider.unavailable != null)
        _unavailableProvider(context, provider)
      else ...[
        if (again == null && providers.length > 1) ...[
          DropdownButtonFormField<String>(
            key: const Key('account-provider'),
            initialValue: provider.id,
            isExpanded: true,
            // As high as its words: one that cannot be used says why under its title.
            itemHeight: null,
            selectedItemBuilder: (context) => [for (final each in providers) _providerTitle(context, each)],
            decoration: InputDecoration(labelText: words.provider, border: const OutlineInputBorder(), isDense: true),
            items: [
              for (final each in providers)
                DropdownMenuItem(
                  value: each.id,
                  enabled: each.unavailable == null,
                  child: each.unavailable == null
                      ? _providerTitle(context, each)
                      : MergeSemantics(
                          child: Semantics(
                            enabled: false,
                            child: Padding(
                              padding: const EdgeInsets.symmetric(vertical: 4),
                              child: Column(mainAxisSize: MainAxisSize.min, crossAxisAlignment: CrossAxisAlignment.start, children: [
                                DefaultTextStyle.merge(style: TextStyle(color: Theme.of(context).disabledColor), child: _providerTitle(context, each)),
                                Text(plainText(each.unavailable!), style: _whyStyle(context)),
                              ]),
                            ),
                          ),
                        ),
                ),
            ],
            onChanged: (id) {
              final chosen = providers.where((each) => each.id == id).firstOrNull;
              if (chosen == null || chosen.id == provider.id) return;
              _provider = chosen;
              _suggest();
              unawaited(_loadCatalog());
            },
          ),
          const SizedBox(height: 12),
        ],
        if (again == null) ...[
          TextField(
            key: const Key('account-name'),
            controller: _name,
            autofocus: true,
            decoration: InputDecoration(
              labelText: words.name,
              helperText: words.nameHelp,
              errorText: _nameProblem,
              border: const OutlineInputBorder(),
              isDense: true,
            ),
            onChanged: (_) => setState(() {}),
            onSubmitted: (_) => _start(),
          ),
          const SizedBox(height: 16),
        ],
        if (_catalog == null || _offered(_catalog!).length != 1) ...[
          Text(words.signInWith, style: Theme.of(context).textTheme.labelLarge),
          const SizedBox(height: 4),
        ],
        _methods(context, provider, words),
        if (_problem != null) Padding(padding: const EdgeInsets.only(top: 8), child: _error(context, _problem!, key: const Key('account-problem'))),
        if ([?_optionalInputs(context, words), ?widget.options.more?.call(context, AccountDraft(provider: provider, name: again?.name ?? _name.text, method: _chosen))]
            case final more when more.isNotEmpty)
          ExpansionTile(
            key: const Key('account-more'),
            title: Text(words.more),
            tilePadding: EdgeInsets.zero,
            childrenPadding: const EdgeInsets.only(top: 4),
            expandedCrossAxisAlignment: CrossAxisAlignment.stretch,
            shape: const Border(),
            collapsedShape: const Border(),
            maintainState: true,
            children: more,
          ),
      ],
    ]);
  }

  Widget? _optionalInputs(BuildContext context, AccountWords words) {
    final method = _chosen;
    if (method == null || !_allOptional(method) || asksSecret(method.inputs)) return null;
    void given(Map<String, Object?>? values) {
      if (mounted && _method == method.id) setState(() => _extra = values);
    }

    return widget.options.inputs?.call(context, method, given) ??
        AccountForm(key: ObjectKey(method), schema: method.inputs, words: words.fields, onChanged: given);
  }

  Widget _providerTitle(BuildContext context, AccountProviderInfo provider) => Row(mainAxisSize: MainAxisSize.min, children: [
    if (widget.options.providerIcon?.call(context, provider) case final icon?) ...[icon, const SizedBox(width: 8)],
    Flexible(child: Text(shortLine(provider.title) ?? provider.id, overflow: TextOverflow.ellipsis)),
  ]);

  /// The words under something that cannot be chosen, saying why.
  TextStyle? _whyStyle(BuildContext context) =>
      Theme.of(context).textTheme.bodySmall?.copyWith(color: context.chatLook.muted, fontWeight: FontWeight.w600);

  Widget _unavailableProvider(BuildContext context, AccountProviderInfo provider) => ListTile(
    key: Key('unavailable-provider ${provider.id}'),
    contentPadding: EdgeInsets.zero,
    dense: true,
    enabled: false,
    title: _providerTitle(context, provider),
    subtitle: provider.unavailable == null ? null : Text(plainText(provider.unavailable!), style: _whyStyle(context)),
  );

  Widget _methods(BuildContext context, AccountProviderInfo provider, AccountWords words) {
    final title = shortLine(provider.title) ?? provider.id;
    if (_catalogProblem case final problem?) return _error(context, words.catalogFailed(title, problem), key: const Key('account-catalog-problem'));
    final catalog = _catalog;
    if (catalog == null) return _spinner;
    final offered = _offered(catalog);
    if (offered.isEmpty) return Text(words.noMethods(title), key: const Key('account-no-methods'));
    // One way to sign in is no choice, so it has no button to press.
    if (offered.length == 1) return _tile(context, provider, catalog, offered.single, words, alone: true);
    return RadioGroup<String>(
      groupValue: _method,
      onChanged: (id) => setState(() {
        _method = id;
        _extra = const {};
        _problem = null;
      }),
      child: Column(crossAxisAlignment: CrossAxisAlignment.stretch, children: [for (final each in offered) _tile(context, provider, catalog, each, words)]),
    );
  }

  Widget _tile(BuildContext context, AccountProviderInfo provider, AccountCatalog catalog, LoginMethodInfo method, AccountWords words, {bool alone = false}) {
    final theme = Theme.of(context);
    final small = theme.textTheme.bodySmall?.copyWith(color: context.chatLook.muted);
    final kind = catalog.kind(method.produces);
    final reachable = _reachable(method);
    final standards = [for (final each in kind?.provides ?? const <String>[]) widget.options.standardTitle?.call(each) ?? shortLine(each) ?? ''];
    final key = Key('login-method ${method.id}');
    final icon = widget.options.methodIcon?.call(context, provider, method);
    final title = Text(shortLine(method.title) ?? method.id);
    final subtitle = Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
      if (method.description.isNotEmpty) Text(plainText(method.description), style: small),
      if (standards.isNotEmpty) Text(words.supports(standards), style: small),
      for (final notice in kind?.notices ?? const <String>[]) Text(plainText(notice), style: small?.copyWith(color: theme.colorScheme.tertiary)),
      if (method.unavailable case final why?) Text(plainText(why), style: _whyStyle(context)),
      if (!reachable) Text(words.notFromHere, style: _whyStyle(context)),
    ]);
    final tile = alone
        ? ListTile(key: key, contentPadding: EdgeInsets.zero, dense: true, enabled: _usable(method), leading: icon, title: title, subtitle: subtitle)
        : RadioListTile<String>(
            key: key,
            contentPadding: EdgeInsets.zero,
            dense: true,
            value: method.id,
            enabled: _usable(method),
            secondary: icon,
            title: title,
            subtitle: subtitle,
          );
    if (method.unavailable == null || !reachable) return tile;
    final turn = _turn;
    final action = widget.options.unavailableAction?.call(context, provider, method, () async {
      if (mounted && _turn == turn && _signIn == null && _asking == null) {
        await _loadCatalog(restoredMethod: method.id);
      }
    });
    if (action == null) return tile;
    return Row(
      children: [
        Expanded(flex: 2, child: tile),
        const SizedBox(width: 8),
        Flexible(child: action),
      ],
    );
  }

  List<Widget> _chooseActions(LoginMethodInfo? asking, AccountWords words) => [
    if (asking != null)
      TextButton(
        key: const Key('account-back'),
        onPressed: () => setState(() {
          _asking = null;
          _problem = null;
        }),
        child: Text(words.back),
      )
    else
      TextButton(key: const Key('account-cancel'), onPressed: () => Navigator.of(context).pop(), child: Text(words.cancel)),
    FilledButton(
      key: const Key('account-start'),
      onPressed: asking != null
          ? (_given == null ? null : () => _begin(asking, _given!))
          : (_canStart ? _start : null),
      child: Text(words.signIn),
    ),
  ];

  List<Widget> _runningActions(SignIn signIn, AccountWords words) => signIn.running
      ? [
          TextButton(
            key: const Key('account-cancel'),
            onPressed: () {
              signIn.cancel();
              Navigator.of(context).pop();
            },
            child: Text(words.cancel),
          ),
          if (widget.host.keepsSignIns) TextButton(key: const Key('account-later'), onPressed: () => Navigator.of(context).pop(), child: Text(words.later)),
        ]
      : [
          FilledButton(
            key: const Key('account-done'),
            autofocus: true,
            onPressed: () => Navigator.of(context).pop(signIn.account),
            child: Text(signIn.phase == SignInPhase.done ? words.done : words.close),
          ),
        ];
}
