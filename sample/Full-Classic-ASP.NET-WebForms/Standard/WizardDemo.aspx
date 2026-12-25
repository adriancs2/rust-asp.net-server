<%@ Page Title="Wizard" Language="C#" MasterPageFile="~/Site.Master" AutoEventWireup="true" CodeBehind="WizardDemo.aspx.cs" Inherits="ClassASPNET.WizardDemoPage" %>
<asp:Content ID="Body" ContentPlaceHolderID="MainContent" runat="server">
<div class="card">
    <asp:Wizard ID="wizOrder" runat="server" CssClass="wizard" HeaderText="New order" ActiveStepIndex="0" DisplayCancelButton="true" OnNextButtonClick="wizOrder_NextButtonClick" OnPreviousButtonClick="wizOrder_Step" OnFinishButtonClick="wizOrder_FinishButtonClick" OnCancelButtonClick="wizOrder_CancelButtonClick" OnActiveStepChanged="wizOrder_ActiveStepChanged" OnSideBarButtonClick="wizOrder_Step">
        <SideBarStyle Width="140px" />
        <CancelButtonStyle CssClass="btn-plain" />
        <WizardSteps>
            <asp:WizardStep ID="stepWho" runat="server" Title="Customer" StepType="Start">
                <div class="field"><asp:Label ID="lblCustomer" runat="server" AssociatedControlID="txtCustomer" Text="Customer name" /><asp:TextBox ID="txtCustomer" runat="server" /></div>
            </asp:WizardStep>
            <asp:WizardStep ID="stepWhat" runat="server" Title="Items">
                <asp:CheckBoxList ID="cblItems" runat="server"><asp:ListItem>Desk</asp:ListItem><asp:ListItem>Chair</asp:ListItem><asp:ListItem>Lamp</asp:ListItem></asp:CheckBoxList>
            </asp:WizardStep>
            <asp:TemplatedWizardStep ID="stepNotes" runat="server" Title="Notes">
                <ContentTemplate><asp:TextBox ID="txtNotes" runat="server" TextMode="MultiLine" /></ContentTemplate>
            </asp:TemplatedWizardStep>
            <asp:WizardStep ID="stepReview" runat="server" Title="Review" StepType="Finish" AllowReturn="true">
                <asp:Literal ID="litReview" runat="server" Mode="Encode" />
            </asp:WizardStep>
            <asp:WizardStep ID="stepDone" runat="server" Title="Done" StepType="Complete">
                <asp:Label ID="lblDone" runat="server" />
            </asp:WizardStep>
        </WizardSteps>
    </asp:Wizard>
</div>
</asp:Content>
