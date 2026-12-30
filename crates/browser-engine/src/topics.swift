import Foundation
import FoundationModels

// The default system model runs on device. No browser content, URLs or history
// leave the process for a network service.
private func organize(_ titles: String, instructions: String, minPages: Int, maxPages: Int, maxTopics: Int, temperature: Double) async throws -> String {
    let session = LanguageModelSession(instructions: Instructions(instructions))
    let topic = DynamicGenerationSchema(name: "Topic", properties: [
        .init(name: "name", description: "One or two words summarizing the common subject", schema: .init(type: String.self)),
        .init(name: "pages", description: "Distinct page numbers from the input",
              schema: .init(arrayOf: .init(type: Int.self), minimumElements: minPages, maximumElements: maxPages))
    ])
    let schema = try GenerationSchema(root: .init(name: "Topics", properties: [
        .init(name: "topics", schema: .init(arrayOf: topic, maximumElements: maxTopics))
    ]), dependencies: [])
    let result = try await session.respond(to: titles, schema: schema,
                                           options: GenerationOptions(temperature: temperature))
    return result.content.jsonString
}

@_cdecl("roam_organize_tabs")
public func organizeTabs(_ titles: UnsafePointer<CChar>, _ prompt: UnsafePointer<CChar>,
                         _ minPages: Int, _ maxPages: Int, _ maxTopics: Int, _ temperature: Double, _ token: UInt,
                         _ finish: @escaping @convention(c) (UInt, UnsafePointer<CChar>) -> Void) {
    let input = String(cString: titles)
    let instructions = String(cString: prompt)
    Task.detached(priority: .utility) {
        var result = ""
        if SystemLanguageModel.default.isAvailable {
            result = (try? await organize(input, instructions: instructions, minPages: minPages, maxPages: maxPages, maxTopics: maxTopics, temperature: temperature)) ?? ""
        }
        result.withCString { finish(token, $0) }
    }
}
