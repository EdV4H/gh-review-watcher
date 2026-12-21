import Carbon.HIToolbox
import Foundation
import GhrwKit

/// A system-wide shortcut through Carbon's `RegisterEventHotKey`, which needs
/// no accessibility permission. Unregistered when released.
final class GlobalHotKey {
    private var ref: EventHotKeyRef?
    private var handler: EventHandlerRef?
    private let action: () -> Void

    /// Nil when the shortcut is taken by another app or cannot be registered.
    init?(_ spec: HotkeySpec, action: @escaping () -> Void) {
        self.action = action
        var type = EventTypeSpec(eventClass: OSType(kEventClassKeyboard), eventKind: UInt32(kEventHotKeyPressed))
        let me = Unmanaged.passUnretained(self).toOpaque()
        let installed = InstallEventHandler(GetApplicationEventTarget(), { _, _, userData in
            guard let userData else { return OSStatus(eventNotHandledErr) }
            let hotKey = Unmanaged<GlobalHotKey>.fromOpaque(userData).takeUnretainedValue()
            DispatchQueue.main.async { hotKey.action() }
            return OSStatus(noErr)
        }, 1, &type, me, &handler)
        guard installed == noErr else { return nil }
        // 'ghrw'
        let id = EventHotKeyID(signature: OSType(0x6768_7277), id: 1)
        let registered = RegisterEventHotKey(spec.keyCode, spec.modifiers, id, GetApplicationEventTarget(), 0, &ref)
        guard registered == noErr else {
            if let handler { RemoveEventHandler(handler) }
            handler = nil
            return nil
        }
    }

    deinit {
        if let ref { UnregisterEventHotKey(ref) }
        if let handler { RemoveEventHandler(handler) }
    }
}
